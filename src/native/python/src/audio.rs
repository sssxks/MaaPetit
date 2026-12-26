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
pub(crate) struct KnockStream {
    stream: petit_audio::KnockStream,
    samples: Vec<f64>,
}

#[pymethods]
impl KnockStream {
    #[new]
    fn new() -> Self {
        Self {
            stream: petit_audio::KnockStream::default(),
            samples: Vec::new(),
        }
    }

    fn feed(
        &mut self,
        py: Python<'_>,
        samples: PyBuffer<f64>,
        at: f64,
        received: f64,
    ) -> PyResult<(bool, Vec<f64>)> {
        self.samples.resize(samples.item_count(), 0.);
        samples.copy_to_slice(py, &mut self.samples)?;
        Ok(py.detach(|| {
            let block = self.stream.feed(&self.samples, at, received);
            (block.audible, block.times.to_vec())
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

use petit_audio::{Resampler, SampleFormat, Timeline};
use pyo3::{
    exceptions::{PyOSError, PyRuntimeError},
    types::PyByteArray,
};
use std::num::NonZeroU32;

fn audio_rate(rate: i64) -> PyResult<NonZeroU32> {
    u32::try_from(rate)
        .ok()
        .and_then(NonZeroU32::new)
        .ok_or_else(|| PyValueError::new_err(format!("invalid sample rate {rate}")))
}

// NumPy borrows this writable storage. The capture thread clips in place.
pub(super) fn sample_bytes<'py>(
    py: Python<'py>,
    samples: &[f64],
) -> PyResult<Bound<'py, PyByteArray>> {
    PyByteArray::new_with(py, std::mem::size_of_val(samples), |bytes| {
        for (dest, sample) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(samples) {
            *dest = sample.to_ne_bytes();
        }
        Ok(())
    })
}

/// Offline WAVE layout validation, including on hosts without WASAPI.
#[pyfunction]
pub(crate) fn audio_wave_is_float(
    tag: u16,
    channels: u16,
    bits: u16,
    block_align: u16,
    extra: u16,
    subtype: u128,
) -> PyResult<bool> {
    let format = SampleFormat::from_wave(tag, channels, bits, block_align, extra, Some(subtype))
        .map_err(PyOSError::new_err)?;
    Ok(format.is_float())
}

#[pyfunction]
pub(crate) fn audio_mono<'py>(
    py: Python<'py>,
    raw: &[u8],
    frames: usize,
    channels: usize,
    bits: i64,
    is_float: bool,
) -> PyResult<Bound<'py, PyByteArray>> {
    let format = u16::try_from(bits)
        .ok()
        .and_then(|bits| SampleFormat::packed(bits, is_float))
        .ok_or_else(|| {
            let kind = if is_float { "float" } else { "PCM" };
            PyOSError::new_err(format!("unsupported {kind} sample size {bits}"))
        })?;
    let mut output = Vec::new();
    format
        .decode_mono(raw, channels, frames, &mut output)
        .map_err(PyValueError::new_err)?;
    sample_bytes(py, &output)
}

#[pyclass(module = "maapetit._native")]
pub(crate) struct AudioResampler {
    inner: Resampler,
    input: Vec<f64>,
}

#[pymethods]
impl AudioResampler {
    #[new]
    fn new(rate: i64) -> PyResult<Self> {
        Ok(Self {
            inner: Resampler::new(audio_rate(rate)?),
            input: Vec::new(),
        })
    }

    #[getter]
    fn step(&self) -> f64 {
        self.inner.step()
    }
    #[getter]
    fn delay(&self) -> f64 {
        self.inner.delay()
    }
    fn reset(&mut self) {
        self.inner.reset();
    }

    fn process<'py>(
        &mut self,
        py: Python<'py>,
        samples: PyBuffer<f64>,
    ) -> PyResult<Bound<'py, PyByteArray>> {
        self.input.resize(samples.item_count(), 0.0);
        samples.copy_to_slice(py, &mut self.input)?;
        sample_bytes(py, self.inner.process(&self.input))
    }
}

#[pyclass(module = "maapetit._native")]
pub(crate) struct AudioTimeline {
    inner: Option<Timeline>,
    input: Vec<f64>,
}

type Block<'py> = (f64, u64, Bound<'py, PyByteArray>, bool);

impl AudioTimeline {
    pub(super) fn begin(&mut self, rate: NonZeroU32) -> &mut Timeline {
        if let Some(clock) = self.inner.as_mut() {
            clock.begin_stream(rate);
        }
        self.inner.get_or_insert_with(|| Timeline::new(rate))
    }
}

#[pymethods]
impl AudioTimeline {
    #[new]
    fn new() -> Self {
        Self {
            inner: None,
            input: Vec::new(),
        }
    }

    fn begin_stream(&mut self, rate: i64) -> PyResult<()> {
        self.begin(audio_rate(rate)?);
        Ok(())
    }

    fn push<'py>(
        &mut self,
        py: Python<'py>,
        mono: PyBuffer<f64>,
        qpc: Option<f64>,
        discontinuity: bool,
        received: f64,
    ) -> PyResult<Vec<Block<'py>>> {
        let timeline = self
            .inner
            .as_mut()
            .ok_or_else(|| PyRuntimeError::new_err("begin_stream() must come first"))?;
        self.input.resize(mono.item_count(), 0.0);
        mono.copy_to_slice(py, &mut self.input)?;
        let mut blocks = Vec::new();
        timeline.push(&self.input, qpc, discontinuity, received, |b| {
            blocks
                .push(sample_bytes(py, b.samples).map(|samples| (b.t, b.position, samples, b.gap)));
        });
        blocks.into_iter().collect()
    }
}
