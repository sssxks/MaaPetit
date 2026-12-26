use pyo3::{buffer::PyBuffer, exceptions::PyValueError, prelude::*};

#[pyclass(module = "maapetit._native")]
pub(crate) struct KnockDetector {
    inner: petit_audio::KnockDetector,
    samples: Vec<f32>,
}

#[pymethods]
impl KnockDetector {
    #[new]
    fn new(sample_rate: i64) -> PyResult<Self> {
        let rate = u32::try_from(sample_rate)
            .ok()
            .and_then(std::num::NonZeroU32::new)
            .ok_or_else(|| PyValueError::new_err("sample_rate must be positive"))?;
        Ok(Self {
            inner: petit_audio::KnockDetector::new(rate),
            samples: Vec::new(),
        })
    }

    #[getter]
    fn _win(&self) -> usize {
        self.inner.window_len()
    }
    #[getter]
    fn _lookahead(&self) -> usize {
        self.inner.lookahead()
    }
    #[getter]
    fn _pending_start(&self) -> u64 {
        self.inner.pending_start()
    }
    #[getter]
    fn _total(&self) -> u64 {
        self.inner.total()
    }

    fn feed(&mut self, py: Python<'_>, samples: PyBuffer<f32>) -> PyResult<Vec<u64>> {
        self.samples.resize(samples.item_count(), 0.0);
        samples.copy_to_slice(py, &mut self.samples)?;
        Ok(py.detach(|| {
            let mut events = Vec::new();
            self.inner.feed(&self.samples, &mut events);
            events
        }))
    }
}
