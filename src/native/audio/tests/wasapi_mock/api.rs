use pyo3::prelude::*;
use std::cell::RefCell;
use windows::Win32::{
    Media::Audio::*,
    System::Com::{CLSCTX_ALL, StructuredStorage::PROPVARIANT},
};
use windows_core::{GUID, HRESULT, Interface, PCWSTR, Result};

thread_local! {
    static FIXTURE: RefCell<Option<Py<PyAny>>> = const { RefCell::new(None) };
}

#[pyfunction]
pub(super) fn install(fixture: Py<PyAny>) {
    FIXTURE.set(Some(fixture));
}

fn fixture<T>(f: impl FnOnce(&Bound<'_, PyAny>) -> T) -> T {
    Python::attach(|py| FIXTURE.with_borrow(|slot| f(slot.as_ref().unwrap().bind(py))))
}

pub(super) unsafe fn initialize() -> HRESULT {
    HRESULT(fixture(|obj| {
        obj.call_method0("initialize").unwrap().extract().unwrap()
    }))
}
pub(super) unsafe fn uninitialize() {
    fixture(|obj| {
        obj.call_method0("uninitialize").unwrap();
    });
}

pub(super) unsafe fn activate(
    path: PCWSTR,
    iid: &GUID,
    variant: &PROPVARIANT,
    handler: &IActivateAudioInterfaceCompletionHandler,
) -> Result<IActivateAudioInterfaceAsyncOperation> {
    let (hr, raw): (i32, usize) = fixture(|obj| {
        obj.call_method1(
            "activate",
            (
                path.0 as usize,
                std::ptr::from_ref(iid) as usize,
                std::ptr::from_ref(variant) as usize,
                handler.as_raw() as usize,
            ),
        )
        .unwrap()
        .extract()
        .unwrap()
    });
    HRESULT(hr).ok()?;
    // SAFETY: the fixture hands out one owning reference to the fake vtable.
    unsafe { windows_core::Type::from_abi(raw as _) }
}

pub(super) unsafe fn enumerator() -> Result<IMMDeviceEnumerator> {
    let (hr, raw): (i32, usize) = fixture(|obj| {
        obj.call_method1(
            "create",
            (
                std::ptr::from_ref(&MMDeviceEnumerator) as usize,
                CLSCTX_ALL.0,
                std::ptr::from_ref(&IMMDeviceEnumerator::IID) as usize,
            ),
        )
        .unwrap()
        .extract()
        .unwrap()
    });
    HRESULT(hr).ok()?;
    // SAFETY: the fixture hands out one owning reference to the fake vtable.
    unsafe { windows_core::Type::from_abi(raw as _) }
}

pub(super) unsafe fn free(wave: *mut WAVEFORMATEX) {
    fixture(|obj| {
        obj.call_method1("free", (wave as usize,)).unwrap();
    });
}
