//! Offline-only PyO3 harness. Builds the real capture loop against fake COM
//! entry points. No production extension contains these test hooks.
#![cfg(windows)]

extern crate petit_audio as dsp;
extern crate self as petit_audio;

pub use dsp::{KnockDetector, KnockTimer, Resampler, SampleFormat, Timeline};
mod api;
#[path = "../../../python/src/audio.rs"]
mod audio;
#[path = "../../src/wasapi/backend.rs"]
mod backend;
#[path = "../../../python/src/wasapi.rs"]
mod wasapi;
pub use backend::{AudioApartment, Loopback, Packet, window_process_id};
use pyo3::{exceptions::PyOSError, prelude::*};
use std::{num::NonZeroU32, time::Duration};

type Readout = (Vec<f64>, Option<f64>, f64, bool);

// For individual packet and wait assertions only. End-to-end tests use
// wasapi::register directly and never store a native stream in Python.
#[pyclass(unsendable)]
struct Probe(Option<Loopback>);

#[pymethods]
impl Probe {
    #[new]
    fn new(py: Python<'_>, pid: u32, timeout: f64, stopped: Py<PyAny>) -> PyResult<Py<Self>> {
        py.detach(|| {
            let apartment = AudioApartment::join().map_err(PyOSError::new_err)?;
            let stream = match NonZeroU32::new(pid) {
                None => apartment.system(),
                Some(pid) => apartment.process(pid, Duration::from_secs_f64(timeout), || {
                    Python::attach(|py| stopped.call0(py).unwrap().extract(py).unwrap())
                }),
            }
            .map_err(PyOSError::new_err)?;
            Python::attach(|py| Py::new(py, Self(Some(stream))))
        })
    }

    fn format(&self) -> (u32, u16, u16, bool, u16) {
        let fmt = self.0.as_ref().unwrap().format();
        (
            fmt.rate.get(),
            fmt.channels,
            fmt.block_align / fmt.channels * 8,
            matches!(fmt.sample, SampleFormat::Float32 | SampleFormat::Float64),
            fmt.block_align,
        )
    }

    fn read(&mut self) -> PyResult<Option<Readout>> {
        Ok(self
            .live()?
            .read()
            .map_err(PyOSError::new_err)?
            .map(|p| (p.mono.to_vec(), p.qpc, p.received, p.discontinuity)))
    }

    fn wait(&mut self, timeout: f64) -> PyResult<()> {
        self.live()?
            .wait(Duration::from_secs_f64(timeout))
            .map_err(PyOSError::new_err)
    }

    fn close(&mut self) {
        self.0 = None;
    }
}

impl Probe {
    fn live(&mut self) -> PyResult<&mut Loopback> {
        self.0
            .as_mut()
            .ok_or_else(|| PyOSError::new_err("closed stream"))
    }
}

#[pymodule]
fn wasapi_mock(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Probe>()?;
    m.add_function(wrap_pyfunction!(audio::audio_mono, m)?)?;
    m.add_function(wrap_pyfunction!(audio::audio_wave_is_float, m)?)?;
    m.add_class::<audio::AudioTimeline>()?;
    m.add_function(wrap_pyfunction!(api::install, m)?)?;
    wasapi::register(m)
}
