use super::audio::{AudioTimeline, sample_bytes};
use petit_audio::{AudioApartment, SampleFormat};
use pyo3::{
    exceptions::{PyOSError, PyRuntimeError},
    prelude::*,
};
use std::{num::NonZeroU32, time::Duration};

#[pyfunction]
fn audio_window_process_id(hwnd: usize) -> Option<u32> {
    petit_audio::window_process_id(hwnd).map(NonZeroU32::get)
}

#[pyfunction]
fn audio_process_loopback(
    py: Python<'_>,
    timeline: &mut AudioTimeline,
    pid: u32,
    stopped: Py<PyAny>,
    opened: Py<PyAny>,
    publish: Py<PyAny>,
    failed: Py<PyAny>,
) -> PyResult<()> {
    let pid = NonZeroU32::new(pid).ok_or_else(|| PyOSError::new_err("invalid process id 0"))?;
    capture(
        py,
        timeline,
        Source::Process(pid),
        stopped,
        opened,
        publish,
        failed,
    )
}

#[pyfunction]
fn audio_system_loopback(
    py: Python<'_>,
    timeline: &mut AudioTimeline,
    stopped: Py<PyAny>,
    opened: Py<PyAny>,
    publish: Py<PyAny>,
    failed: Py<PyAny>,
) -> PyResult<()> {
    capture(
        py,
        timeline,
        Source::System,
        stopped,
        opened,
        publish,
        failed,
    )
}

enum Source {
    Process(NonZeroU32),
    System,
}

fn capture(
    py: Python<'_>,
    timeline: &mut AudioTimeline,
    source: Source,
    stopped: Py<PyAny>,
    opened: Py<PyAny>,
    publish: Py<PyAny>,
    failed: Py<PyAny>,
) -> PyResult<()> {
    // detach is synchronous. The apartment, stream, and all their destructors
    // stay on the capture thread, including on cancellation or Python errors.
    py.detach(move || {
        let stopping = || Python::attach(|py| stopped.call0(py)?.extract::<bool>(py));
        let apartment = AudioApartment::join().map_err(PyRuntimeError::new_err)?;
        let mut stream = match source {
            Source::Process(pid) => {
                let mut error = None;
                let result = apartment.process(pid, Duration::from_secs(2), || {
                    stopping().unwrap_or_else(|err| {
                        error = Some(err);
                        true
                    })
                });
                if let Some(err) = error {
                    return Err(err);
                }
                result
            }
            Source::System => apartment.system(),
        }
        .map_err(PyOSError::new_err)?;
        let fmt = stream.format();
        let float = matches!(fmt.sample, SampleFormat::Float32 | SampleFormat::Float64);
        let bits = fmt.block_align / fmt.channels * 8;
        let clock = timeline.begin(fmt.rate);
        Python::attach(|py| {
            opened.call1(
                py,
                (fmt.rate.get(), fmt.channels, bits, float, fmt.block_align),
            )
        })?;
        // Notify readers before Stop and interface release, which can block
        // after device loss. No failure during streaming can trigger fallback.
        let mut pump = || -> PyResult<()> {
            while !stopping()? {
                let Some(packet) = stream.read().map_err(PyOSError::new_err)? else {
                    stream
                        .wait(Duration::from_millis(20))
                        .map_err(PyOSError::new_err)?;
                    continue;
                };
                let mut result = Ok(());
                clock.push(
                    packet.mono,
                    packet.qpc,
                    packet.discontinuity,
                    packet.received,
                    |block| {
                        if result.is_ok() {
                            result = Python::attach(|py| {
                                let data = sample_bytes(py, block.samples)?;
                                publish.call1(py, (block.t, block.position, data, block.gap))?;
                                Ok::<_, PyErr>(())
                            });
                        }
                    },
                );
                result?;
            }
            Ok(())
        };
        if let Err(err) = pump() {
            Python::attach(|py| failed.call1(py, (err.value(py),)))?;
        }
        Ok(())
    })
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(audio_window_process_id, m)?)?;
    m.add_function(wrap_pyfunction!(audio_process_loopback, m)?)?;
    m.add_function(wrap_pyfunction!(audio_system_loopback, m)?)?;
    Ok(())
}
