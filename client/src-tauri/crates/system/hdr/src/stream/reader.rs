//! Client side of the v4 single-reader WGC transport.
use super::{own, raw, View, HEADER};
use std::{io, os::windows::io::OwnedHandle};
use windows::{
    core::{GUID, HSTRING},
    Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
        System::{
            Memory::{CreateFileMappingW, PAGE_READWRITE},
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            Threading::{
                CreateEventW, CreateMutexW, OpenEventW, ReleaseMutex, SetEvent,
                WaitForSingleObject, EVENT_MODIFY_STATE,
            },
        },
    },
};

fn mapping(name: &str, bytes: usize) -> io::Result<(View, OwnedHandle)> {
    // SAFETY: page-file backed object, bounded to a single frame.
    let file = own(unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            None,
            PAGE_READWRITE,
            0,
            bytes as u32,
            &HSTRING::from(name),
        )?
    });
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok((View::map(&file, bytes)?, file))
}

/// Single-threaded. The owning thread releases the subscription mutex on drop.
pub struct FrameReader {
    request: OwnedHandle,
    ready: OwnedHandle,
    owner: OwnedHandle,
    // A view keeps pages alive, but Windows removes the mapping name
    // when the last file handle closes. The host opens it on first request.
    _files: [OwnedHandle; 2],
    header: View,
    image: View,
    bytes: usize,
    after: i64,
    frequency: i64,
    attached: bool,
}

impl FrameReader {
    pub fn subscribe(name: &str, source: (i32, i32), target: (u32, u32)) -> io::Result<Self> {
        let id = name
            .strip_prefix("Local\\MaaPetitFrames-v4-")
            .ok_or(io::ErrorKind::InvalidInput)?;
        if id.len() != 32
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || source.0 <= 0
            || source.1 <= 0
            || !(1..=8192).contains(&target.0)
            || !(1..=8192).contains(&target.1)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut frequency = 0;
        // SAFETY: names are validated and owned for each call. The exclusive
        // ready event prevents two clients from sharing one response.
        let (request, ready) = unsafe {
            QueryPerformanceFrequency(&mut frequency)?;
            let request = own(OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(name))?);
            let ready = own(CreateEventW(
                None,
                false,
                false,
                &HSTRING::from(format!("{name}-ready")),
            )?);
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            (request, ready)
        };
        let bytes = (target.0 * target.1 * 3) as usize;
        let key = GUID::new()?.to_u128() as u64;
        let (header, header_file) = mapping(&format!("{name}-image"), HEADER)?;
        let (image, image_file) = mapping(&format!("{name}-image-{key:016x}"), bytes)?;
        // SAFETY: acquire ownership last, before publishing the first request.
        // View is page-aligned and HEADER contains exactly five 64-bit words.
        let owner = unsafe {
            let owner = own(CreateMutexW(
                None,
                true,
                &HSTRING::from(format!("{name}-owner")),
            )?);
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            header.0.Value.cast::<[u64; 5]>().write_volatile([
                source.0 as u64 | (source.1 as u64) << 32,
                target.0 as u64 | (target.1 as u64) << 32,
                0,
                (-2i64) as u64,
                key,
            ]);
            owner
        };
        Ok(Self {
            request,
            ready,
            owner,
            _files: [header_file, image_file],
            header,
            image,
            bytes,
            after: 0,
            frequency,
            attached: false,
        })
    }
    pub fn after_input(&mut self) -> io::Result<()> {
        let mut now = 0;
        // SAFETY: writable QPC output. WGC timestamps are in 100 ns ticks.
        unsafe { QueryPerformanceCounter(&mut now)? };
        self.after = self
            .after
            .max((now as i128 * 10_000_000 / self.frequency as i128) as i64);
        Ok(())
    }
    /// Returns false for a quiet window. On error drop this reader before retrying.
    pub fn snapshot(&mut self, output: &mut Vec<u8>) -> io::Result<bool> {
        let words = self.header.0.Value.cast::<i64>();
        // SAFETY: mutually exclusive request/reply phases. Only copy the
        // negotiated byte count to owned memory after the host has replied.
        unsafe {
            words.add(2).write_volatile(self.after);
            words.add(3).write_volatile(-2);
            SetEvent(raw(&self.request))?;
            if WaitForSingleObject(raw(&self.ready), 2000) != WAIT_OBJECT_0 {
                self.attached = false;
                return Err(io::ErrorKind::TimedOut.into());
            }
            let stamp = words.add(3).read_volatile();
            self.attached = stamp != -2;
            if stamp == 0 {
                return Ok(false);
            }
            if stamp <= self.after {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.after = stamp;
            output.resize(self.bytes, 0);
            self.image
                .0
                .Value
                .cast::<u8>()
                .copy_to_nonoverlapping(output.as_mut_ptr(), self.bytes);
        }
        Ok(true)
    }
}
impl Drop for FrameReader {
    fn drop(&mut self) {
        // SAFETY: the reader is thread-bound by its mapped views. Keep both
        // mappings and the event alive until the host acknowledges release.
        unsafe {
            if ReleaseMutex(raw(&self.owner)).is_ok() && self.attached {
                WaitForSingleObject(raw(&self.ready), 2000);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::{Reply, SharedImage};
    use windows::Win32::System::Threading::{
        OpenMutexW, MUTEX_MODIFY_STATE, SYNCHRONIZATION_SYNCHRONIZE,
    };

    #[test]
    fn host_can_open_both_mappings_after_subscribe_returns() -> io::Result<()> {
        let name = format!("Local\\MaaPetitFrames-v4-{:032x}", GUID::new()?.to_u128());
        // SAFETY: unique test server, same auto-reset request as the desktop.
        let request = own(unsafe { CreateEventW(None, false, false, &HSTRING::from(&name))? });
        let mut reader = FrameReader::subscribe(&name, (1920, 1080), (2, 1))?;
        assert!(FrameReader::subscribe(&name, (1920, 1080), (2, 1)).is_err());
        let host = std::thread::spawn(move || -> io::Result<()> {
            let mut image = SharedImage::open(&HSTRING::from(format!("{name}-image")))?;
            // SAFETY: the server owns all three event/mutex handles.
            let reply = own(unsafe {
                OpenEventW(
                    EVENT_MODIFY_STATE,
                    false,
                    &HSTRING::from(format!("{name}-ready")),
                )?
            });
            let owner = own(unsafe {
                OpenMutexW(
                    SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
                    false,
                    &HSTRING::from(format!("{name}-owner")),
                )?
            });
            for n in 0..3 {
                assert_eq!(
                    unsafe { WaitForSingleObject(raw(&request), 2000) },
                    WAIT_OBJECT_0
                );
                image.respond(|_, after, buf| match n {
                    0 => {
                        buf.fill(7);
                        Reply::Frame(23)
                    }
                    1 => {
                        assert_eq!(after, 23);
                        Reply::Quiet
                    }
                    _ => Reply::Frame(23),
                });
                unsafe { SetEvent(raw(&reply))? };
            }
            assert_eq!(
                unsafe { WaitForSingleObject(raw(&owner), 2000) },
                WAIT_OBJECT_0
            );
            drop(image);
            unsafe {
                ReleaseMutex(raw(&owner))?;
                SetEvent(raw(&reply))?
            };
            Ok(())
        });
        let mut data = vec![];
        assert!(reader.snapshot(&mut data)?);
        assert_eq!(data, vec![7; 6]);
        assert!(!reader.snapshot(&mut data)?);
        assert!(reader.snapshot(&mut data).is_err());
        drop(reader);
        host.join().unwrap()
    }
}
