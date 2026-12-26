use super::api;
use crate::SampleFormat;
use std::{num::NonZeroU32, time::Duration};
use windows::Win32::Media::Audio::*;
use windows_core::Interface;

mod activation;
mod format;
mod stream;

pub use format::MixFormat;
pub use stream::{AudioApartment, Loopback, Packet};

type Result<T> = std::result::Result<T, String>;

trait Context<T> {
    fn at(self, name: &str) -> Result<T>;
}

impl<T> Context<T> for windows_core::Result<T> {
    fn at(self, name: &str) -> Result<T> {
        self.map_err(|err| format!("{name} failed (HRESULT 0x{:08X})", err.code().0))
    }
}

pub fn window_process_id(hwnd: usize) -> Option<NonZeroU32> {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetWindowThreadProcessId};
    let mut pid = 0;
    // SAFETY: Windows validates the opaque window handle and writes to a local DWORD.
    let thread = unsafe { GetWindowThreadProcessId(HWND(hwnd as _), Some(&mut pid)) };
    if thread == 0 {
        None
    } else {
        NonZeroU32::new(pid)
    }
}
