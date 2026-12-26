use super::*;
use std::{marker::PhantomData, rc::Rc};
use windows::Win32::{
    Foundation::{HANDLE, RPC_E_CHANGED_MODE, WAIT_FAILED},
    System::{
        Com::CLSCTX_ALL,
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        Threading::{CreateEventW, WaitForSingleObject},
    },
};
use windows_core::Owned;

pub struct AudioApartment {
    owed: bool,
    _thread: PhantomData<Rc<()>>,
}

impl AudioApartment {
    pub fn join() -> Result<Self> {
        // SAFETY: null reserved argument. Both S_OK and S_FALSE must be balanced.
        let hr = unsafe { api::initialize() };
        let owed = hr != RPC_E_CHANGED_MODE;
        if owed {
            hr.ok().at("CoInitializeEx")?;
        }
        Ok(Self {
            owed,
            _thread: PhantomData,
        })
    }
}

impl Drop for AudioApartment {
    fn drop(&mut self) {
        if self.owed {
            // SAFETY: !Send, dropped after releasing all apartment-bound interfaces.
            unsafe { api::uninitialize() }
        }
    }
}

struct DeviceFormat(*mut WAVEFORMATEX);
impl Drop for DeviceFormat {
    fn drop(&mut self) {
        // SAFETY: unique allocation from GetMixFormat.
        unsafe { api::free(self.0) }
    }
}

/// A single shared-mode render loopback, bound to the thread that opened it.
/// Drop order matters: Stop, capture service, client, event, COM apartment.
pub struct Loopback {
    started: bool,
    capture: IAudioCaptureClient,
    client: IAudioClient,
    event: Owned<HANDLE>,
    _apartment: AudioApartment,
    format: MixFormat,
    frequency: f64,
    mono: Vec<f64>,
}

/// Mono samples remain valid until the next read. Both times use the Windows
/// performance counter epoch, in seconds.
pub struct Packet<'a> {
    pub mono: &'a [f64],
    pub qpc: Option<f64>,
    pub received: f64,
    pub discontinuity: bool,
}

impl AudioApartment {
    /// Activate only this process tree. Never switches to a device on failure.
    pub fn process(
        self,
        pid: NonZeroU32,
        timeout: Duration,
        stopped: impl FnMut() -> bool,
    ) -> Result<Loopback> {
        let client = activation::activate(pid, timeout, stopped)?;
        // SAFETY: process loopback has no mix format. Supply a complete PCM float header.
        unsafe {
            Loopback::start(
                self,
                client,
                &format::PROCESS_FORMAT,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                "IAudioClient.Initialize(process loopback)",
            )
        }
    }

    /// Captures **all** playback on the default render endpoint. The caller
    /// must explicitly authorize this source.
    pub fn system(self) -> Result<Loopback> {
        // SAFETY: COM is initialized on this thread. Keep the original device
        // allocation (including any extension) alive through Initialize.
        unsafe {
            let enumerator = api::enumerator().at("CoCreateInstance(MMDeviceEnumerator)")?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .at("GetDefaultAudioEndpoint")?;
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .at("IMMDevice.Activate(IAudioClient)")?;
            let wave = DeviceFormat(client.GetMixFormat().at("IAudioClient.GetMixFormat")?);
            drop(device);
            drop(enumerator);
            Loopback::start(
                self,
                client,
                wave.0,
                0,
                "IAudioClient.Initialize(system loopback)",
            )
        }
    }
}

impl Loopback {
    // SAFETY: wave satisfies MixFormat::parse and lives through Initialize.
    unsafe fn start(
        apartment: AudioApartment,
        client: IAudioClient,
        wave: *const WAVEFORMATEX,
        flags: u32,
        context: &str,
    ) -> Result<Self> {
        // SAFETY: the caller supplies a complete format, checked before starting.
        let format = unsafe { MixFormat::parse(wave)? };
        let flags = flags | AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        // SAFETY: fresh client, shared mode, 200 ms buffer and default session.
        unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, wave, None) }
            .at(context)?;
        let mut frequency = 0;
        // SAFETY: valid out pointer. The event is unnamed, auto-reset and uniquely owned.
        let event = unsafe {
            QueryPerformanceFrequency(&mut frequency).at("QueryPerformanceFrequency")?;
            Owned::new(CreateEventW(None, false, false, None).at("CreateEventW")?)
        };
        // SAFETY: service belongs to this initialized client. Keep the event
        // alive until after releasing the client even if Start fails.
        let capture =
            unsafe { client.GetService() }.at("IAudioClient.GetService(IAudioCaptureClient)")?;
        let mut stream = Self {
            started: false,
            capture,
            client,
            event,
            _apartment: apartment,
            format,
            frequency: frequency as f64,
            mono: Vec::new(),
        };
        unsafe { stream.client.SetEventHandle(*stream.event) }.at("IAudioClient.SetEventHandle")?;
        unsafe { stream.client.Start() }.at("IAudioClient.Start")?;
        stream.started = true;
        Ok(stream)
    }

    pub fn format(&self) -> MixFormat {
        self.format
    }

    pub fn wait(&self, timeout: Duration) -> Result<()> {
        let ms = timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32;
        // SAFETY: event remains owned for the entire wait.
        if unsafe { WaitForSingleObject(*self.event, ms) } == WAIT_FAILED {
            return Err(windows_core::Error::from_win32().to_string());
        }
        Ok(())
    }

    /// Drain one packet or wait briefly for the endpoint. The second
    /// callback argument is the packet arrival time in QPC seconds.
    pub fn pump(
        &mut self,
        clock: &mut crate::Timeline,
        mut publish: impl FnMut(crate::AudioBlock<'_>, f64),
    ) -> Result<()> {
        let Some(packet) = self.read()? else {
            return self.wait(Duration::from_millis(20));
        };
        clock.push(
            packet.mono,
            packet.qpc,
            packet.discontinuity,
            packet.received,
            |block| publish(block, packet.received),
        );
        Ok(())
    }

    pub fn read(&mut self) -> Result<Option<Packet<'_>>> {
        let capture = &self.capture;
        // SAFETY: the capture service is live on its owning thread. Exclusive
        // access prevents any overlapping GetBuffer/ReleaseBuffer pairs.
        if unsafe { capture.GetNextPacketSize() }.at("GetNextPacketSize")? == 0 {
            return Ok(None);
        }
        let (mut data, mut frames, mut flags, mut position, mut qpc) =
            (std::ptr::null_mut(), 0, 0, 0, 0);
        // SAFETY: all out pointers are valid. Use the generated vtable because
        // the projected GetBuffer erases AUDCLNT_S_BUFFER_EMPTY on success.
        let hr = unsafe {
            (capture.vtable().GetBuffer)(
                capture.as_raw(),
                &mut data,
                &mut frames,
                &mut flags,
                &mut position,
                &mut qpc,
            )
        };
        if hr == AUDCLNT_S_BUFFER_EMPTY {
            return Ok(None);
        }
        hr.ok().at("GetBuffer")?;
        let buffer = Buffer { capture, frames };
        let mut ticks = 0;
        // SAFETY: valid out pointer, same QPC clock as Python perf_counter.
        unsafe { QueryPerformanceCounter(&mut ticks) }.at("QueryPerformanceCounter")?;
        let count = frames as usize;
        if count != 0 {
            if data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                self.mono.clear();
                self.mono.resize(count, 0.0);
            } else {
                let len = count
                    .checked_mul(usize::from(self.format.block_align))
                    .filter(|&n| n <= isize::MAX as usize)
                    .ok_or("oversized WASAPI packet")?;
                // SAFETY: WASAPI guarantees frames packed according to Initialize.
                // Decode in place before ReleaseBuffer. No borrowed device bytes escape.
                let raw = unsafe { std::slice::from_raw_parts(data, len) };
                self.format.sample.decode_mono(
                    raw,
                    self.format.channels.into(),
                    count,
                    &mut self.mono,
                )?;
            }
        }
        buffer.release()?;
        Ok((count != 0).then_some(Packet {
            mono: &self.mono,
            qpc: (qpc != 0 && flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0)
                .then_some(qpc as f64 * 1e-7),
            received: ticks as f64 / self.frequency,
            discontinuity: flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0,
        }))
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        // SAFETY: still on the opening thread, before service/client/event release.
        if self.started {
            let _ = unsafe { self.client.Stop() };
        }
    }
}

struct Buffer<'a> {
    capture: &'a IAudioCaptureClient,
    frames: u32,
}

impl Buffer<'_> {
    fn release(self) -> Result<()> {
        let buffer = std::mem::ManuallyDrop::new(self);
        // SAFETY: consume the sole outstanding acquisition, even on HRESULT failure.
        unsafe { buffer.capture.ReleaseBuffer(buffer.frames) }.at("ReleaseBuffer")
    }
}

impl Drop for Buffer<'_> {
    fn drop(&mut self) {
        // SAFETY: early error or unwind before explicit release.
        let _ = unsafe { self.capture.ReleaseBuffer(self.frames) };
    }
}
