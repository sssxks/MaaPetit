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

#[pyclass(module = "maapetit._native")]
pub(crate) struct KnockTimer(petit_audio::KnockTimer);

#[pymethods]
impl KnockTimer {
    #[new]
    fn new(released_at: f64, landing_delay: f64) -> Self {
        Self(petit_audio::KnockTimer::new(released_at, landing_delay))
    }

    fn landed_at(&self, landing_delay: f64) -> f64 {
        self.0.landed_at(landing_delay)
    }

    #[staticmethod]
    fn signal_recent(age: f64, landing_delay: f64, silence_seconds: f64) -> bool {
        petit_audio::KnockTimer::signal_recent(age, landing_delay, silence_seconds)
    }

    fn touch(&mut self, now: f64, landing_delay: f64, silence_seconds: f64) {
        self.0.touch(now, landing_delay, silence_seconds);
    }

    fn silent_seconds(&self, now: f64, last_knock: Option<f64>) -> f64 {
        self.0.silent_seconds(now, last_knock)
    }
}
