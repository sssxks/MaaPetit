use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, StructuredStorage::PROPVARIANT,
};
use windows_core::{GUID, PCWSTR};

pub(super) unsafe fn activate(
    path: PCWSTR,
    iid: &GUID,
    variant: &PROPVARIANT,
    handler: &IActivateAudioInterfaceCompletionHandler,
) -> windows_core::Result<IActivateAudioInterfaceAsyncOperation> {
    // SAFETY: the caller keeps the input storage alive through completion.
    unsafe { ActivateAudioInterfaceAsync(path, iid, Some(variant), handler) }
}

pub(super) unsafe fn enumerator() -> windows_core::Result<IMMDeviceEnumerator> {
    // SAFETY: the caller has joined a COM apartment.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub(super) unsafe fn free(wave: *mut WAVEFORMATEX) {
    // SAFETY: the caller transfers the allocation returned by GetMixFormat.
    unsafe { CoTaskMemFree(Some(wave.cast())) }
}

pub(super) unsafe fn initialize() -> windows_core::HRESULT {
    // SAFETY: caller balances successful calls on this thread.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
}

pub(super) unsafe fn uninitialize() {
    // SAFETY: caller owns an outstanding initialization on this thread.
    unsafe { CoUninitialize() }
}
