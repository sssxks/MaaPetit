use petit_game::{FlickDirection, PondError, PondResponse};
use pyo3::{
    exceptions::{PyIndexError, PyOverflowError, PyValueError, PyZeroDivisionError},
    prelude::*,
};

fn error(err: PondError) -> PyErr {
    match err {
        PondError::ZeroDivision => PyZeroDivisionError::new_err("float division by zero"),
        PondError::InfiniteCommand => {
            PyOverflowError::new_err("cannot convert float infinity to integer")
        }
        PondError::NanCommand => PyValueError::new_err("cannot convert float NaN to integer"),
    }
}

fn direction(axis: i64) -> PyResult<FlickDirection> {
    match axis {
        -2 | 0 => Ok(FlickDirection::X),
        -1 | 1 => Ok(FlickDirection::Y),
        _ => Err(PyIndexError::new_err("tuple index out of range")),
    }
}

// Materialize the legacy mutable deques only when Python requests them.
// Once exposed, read that window back before consuming it, including edits
// through retained references (e.g. device.latencies.extend(...)).
#[pyclass(name = "PondResponse", module = "maapetit._native")]
#[derive(Default)]
struct Response {
    inner: PondResponse,
    latencies: Option<Py<PyAny>>,
    locks: Option<Py<PyAny>>,
    axes: Option<[Py<PyAny>; 2]>,
}

fn deque(
    py: Python<'_>,
    samples: impl for<'a> IntoPyObject<'a>,
    limit: usize,
) -> PyResult<Py<PyAny>> {
    Ok(py
        .import("collections")?
        .getattr("deque")?
        .call1((samples, limit))?
        .unbind())
}

impl Response {
    fn timing(&mut self, py: Python<'_>) -> PyResult<&PondResponse> {
        if let Some(values) = &self.latencies {
            self.inner.replace_delays(values.extract::<Vec<f64>>(py)?);
        }
        self.sync_locks(py)?;
        Ok(&self.inner)
    }

    fn sync_locks(&mut self, py: Python<'_>) -> PyResult<()> {
        if let Some(values) = &self.locks {
            self.inner
                .replace_locks(values.extract::<Vec<(f64, bool)>>(py)?);
        }
        Ok(())
    }

    fn sync_axis(&mut self, py: Python<'_>, axis: FlickDirection) -> PyResult<()> {
        if let Some(values) = &self.axes {
            self.inner
                .replace_samples(axis, values[axis as usize].extract::<Vec<(f64, f64)>>(py)?);
        }
        Ok(())
    }
}

#[pymethods]
impl Response {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    #[getter]
    fn latencies(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        if self.latencies.is_none() {
            self.latencies = Some(deque(py, Vec::<f64>::new(), 5)?);
        }
        Ok(self.latencies.as_ref().unwrap().clone_ref(py))
    }

    #[getter]
    fn locks(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        if self.locks.is_none() {
            self.locks = Some(deque(py, self.inner.locks().to_vec(), 16)?);
        }
        Ok(self.locks.as_ref().unwrap().clone_ref(py))
    }

    #[getter]
    fn axes(&mut self, py: Python<'_>) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
        if self.axes.is_none() {
            self.axes = Some([
                deque(py, self.inner.samples(FlickDirection::X).to_vec(), 16)?,
                deque(py, self.inner.samples(FlickDirection::Y).to_vec(), 16)?,
            ]);
        }
        let [x, y] = self.axes.as_ref().unwrap();
        Ok((x.clone_ref(py), y.clone_ref(py)))
    }

    fn delay(&mut self, py: Python<'_>, fallback: f64) -> PyResult<f64> {
        Ok(self.timing(py)?.delay(fallback))
    }

    fn record_lock(&mut self, py: Python<'_>, offset: [f64; 2], hit: bool) -> PyResult<()> {
        let r = self.inner.record_lock(offset, hit);
        if let Some(locks) = &self.locks {
            locks.call_method1(py, "append", ((r, hit),))?;
        }
        Ok(())
    }

    fn margin(&mut self, py: Python<'_>) -> PyResult<f64> {
        self.sync_locks(py)?;
        Ok(self.inner.margin())
    }

    fn observe_axis(
        &mut self,
        py: Python<'_>,
        axis: i64,
        packet: f64,
        units: i64,
        pixels: f64,
    ) -> PyResult<()> {
        let axis = match direction(axis) {
            Err(_) if PondResponse::axis_gain(packet, units, pixels).is_none() => return Ok(()),
            result => result?,
        };
        if let Some(gain) = self.inner.observe_axis(axis, packet, units, pixels)
            && let Some(axes) = &self.axes
        {
            axes[axis as usize].call_method1(py, "append", ((packet, gain),))?;
        }
        Ok(())
    }

    fn _curve(&mut self, py: Python<'_>, axis: i64) -> PyResult<Option<(f64, f64, f64, f64)>> {
        let axis = direction(axis)?;
        self.sync_axis(py, axis)?;
        Ok(self
            .inner
            .curve(axis)
            .map(|c| (c.packets[0], c.packets[1], c.gains[0], c.gains[1])))
    }

    fn command(
        &mut self,
        py: Python<'_>,
        x: f64,
        y: f64,
        gx: f64,
        gy: f64,
        budget: i32,
    ) -> PyResult<Option<(i64, i64)>> {
        self.sync_axis(py, FlickDirection::X)?;
        self.sync_axis(py, FlickDirection::Y)?;
        Ok(self
            .inner
            .command([x, y], [gx, gy], budget)
            .map_err(error)?
            .map(Into::into))
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Response>()?;
    Ok(())
}
