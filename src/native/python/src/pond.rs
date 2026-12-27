use crate::flick::{Axis, Observation, axis};
use petit_game::{
    FlickTrial, POND_MAX_INTERVAL, POND_MAX_SPEED, PondControl, PondMotion, PondStep, REST_SECONDS,
    SWIM_SECONDS, remaining_fraction,
};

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
    fn sync_delays(&mut self, py: Python<'_>) -> PyResult<()> {
        if let Some(values) = &self.latencies {
            let values = values.bind(py);
            let mut samples = [0.; 5];
            let len = values.len()?.min(samples.len());
            for (i, sample) in samples[..len].iter_mut().enumerate() {
                *sample = values.get_item(i)?.extract()?;
            }
            self.inner.replace_delays(samples.into_iter().take(len));
        }
        Ok(())
    }

    fn timing(&mut self, py: Python<'_>, opening: bool) -> PyResult<&PondResponse> {
        if opening {
            self.sync_delays(py)?;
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

    fn delay<'py>(
        &mut self,
        py: Python<'py>,
        fallback: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        // The empty window returns the caller's fallback unchanged.
        if let Some(values) = &self.latencies
            && !values.bind(py).is_empty()?
        {
            self.sync_delays(py)?;
            Ok(pyo3::types::PyFloat::new(py, self.inner.delay(0.)).into_any())
        } else {
            Ok(fallback.clone())
        }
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

    fn _observe(
        &mut self,
        trial: &Bound<'_, PyAny>,
        input: crate::flick::Motion,
        obs: Observation,
        shift: [f64; 2],
    ) -> PyResult<()> {
        let py = trial.py();
        let hit = match obs.reticle_state.as_str() {
            "hit" => true,
            "miss" => false,
            _ => return Ok(()),
        };
        let (fit, (width, _)) = calibration(trial)?;
        let input = petit_game::FlickMotion::from(input);
        let control = PondControl {
            trial: &fit,
            width,
            vertical: input.vertical_scale,
            z: trial.getattr(pyo3::intern!(py, "z"))?.extract()?,
        };
        if let Some(feedback) = control.feedback(&input, &obs.into(), shift) {
            self.record_lock(py, feedback.offset, hit)?;
            for (i, travel) in feedback.travel.into_iter().enumerate() {
                if let Some(pixels) = travel {
                    self.observe_axis(py, i as i64, feedback.packet, input.sent[i], pixels)?;
                }
            }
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

type XY = (f64, f64);

fn calibration(trial: &Bound<'_, PyAny>) -> PyResult<(FlickTrial, XY)> {
    let (frozen, uncertain, size): ([Axis; 2], [bool; 2], XY) = trial
        .call_method0(pyo3::intern!(trial.py(), "_pond_state"))?
        .extract()?;
    Ok((
        FlickTrial {
            frozen: frozen.map(axis),
            uncertain,
            ..Default::default()
        },
        size,
    ))
}

#[pyfunction]
fn pond_packet_size(dx: i64, dy: i64) -> f64 {
    petit_game::pond_packet_size([dx, dy])
}

#[pyfunction]
fn pond_sweep(
    trial: &Bound<'_, PyAny>,
    origin: [f64; 2],
    aim: [f64; 2],
    gains: [f64; 2],
    vertical: f64,
    budget: i32,
    mut device: Option<PyRefMut<'_, Response>>,
) -> PyResult<(i64, i64)> {
    let py = trial.py();
    let (fit, (width, _)) = calibration(trial)?;
    let control = PondControl {
        trial: &fit,
        width,
        vertical,
        z: trial.getattr(pyo3::intern!(py, "z"))?.extract()?,
    };
    if let Some(d) = &mut device {
        d.sync_axis(py, FlickDirection::X)?;
        d.sync_axis(py, FlickDirection::Y)?;
    }
    control
        .sweep(
            origin,
            aim,
            gains,
            budget,
            device.as_ref().map(|d| &d.inner),
        )
        .map(Into::into)
        .map_err(error)
}

#[pyfunction]
fn pond_remaining_fraction(ranges: Vec<[f64; 2]>, elapsed: f64, horizon: f64) -> PyResult<f64> {
    remaining_fraction(&ranges, elapsed, horizon).map_err(error)
}

#[pyclass(name = "_PondMotion", module = "maapetit._native", subclass)]
#[derive(Default)]
struct Motion {
    inner: PondMotion,
    // Keep the exact frozen observation for Python identity and subclass access.
    last: Option<Py<PyAny>>,
    #[pyo3(get, set)]
    device: Option<Py<Response>>,
}

#[pymethods]
impl Motion {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature=(last=None, velocity=None, ahead=(0.,0.), swimming_s=0., resting_s=0., device=None,
                       first_at=None, first_feedback=None, horizon=0., pre_hold_velocity=None))]
    fn new(
        py: Python<'_>,
        last: Option<Py<PyAny>>,
        velocity: Option<XY>,
        ahead: XY,
        swimming_s: f64,
        resting_s: f64,
        device: Option<Py<Response>>,
        first_at: Option<f64>,
        first_feedback: Option<f64>,
        horizon: f64,
        pre_hold_velocity: Option<XY>,
    ) -> PyResult<Self> {
        let inner = PondMotion {
            last: None,
            velocity: velocity.map(Into::into),
            ahead: ahead.into(),
            swimming_s,
            resting_s,
            first_at,
            first_feedback,
            horizon,
            pre_hold_velocity: pre_hold_velocity.map(Into::into),
        };
        let mut motion = Self {
            inner,
            last: None,
            device,
        };
        motion.set_last(py, last)?;
        Ok(motion)
    }

    #[getter]
    fn last(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.last.as_ref().map(|o| o.clone_ref(py))
    }

    #[setter]
    fn set_last(&mut self, py: Python<'_>, value: Option<Py<PyAny>>) -> PyResult<()> {
        self.inner.last = value
            .as_ref()
            .map(|o| o.extract::<Observation>(py))
            .transpose()?
            .map(Into::into);
        self.last = value;
        Ok(())
    }

    #[getter]
    fn velocity(&self) -> Option<XY> {
        self.inner.velocity.map(Into::into)
    }
    #[setter]
    fn set_velocity(&mut self, value: Option<XY>) {
        self.inner.velocity = value.map(Into::into);
    }
    #[getter]
    fn ahead(&self) -> XY {
        self.inner.ahead.into()
    }
    #[setter]
    fn set_ahead(&mut self, value: XY) {
        self.inner.ahead = value.into();
    }
    #[getter]
    fn swimming_s(&self) -> f64 {
        self.inner.swimming_s
    }
    #[setter]
    fn set_swimming_s(&mut self, value: f64) {
        self.inner.swimming_s = value;
    }
    #[getter]
    fn resting_s(&self) -> f64 {
        self.inner.resting_s
    }
    #[setter]
    fn set_resting_s(&mut self, value: f64) {
        self.inner.resting_s = value;
    }
    #[getter]
    fn first_at(&self) -> Option<f64> {
        self.inner.first_at
    }
    #[setter]
    fn set_first_at(&mut self, value: Option<f64>) {
        self.inner.first_at = value;
    }
    #[getter]
    fn first_feedback(&self) -> Option<f64> {
        self.inner.first_feedback
    }
    #[setter]
    fn set_first_feedback(&mut self, value: Option<f64>) {
        self.inner.first_feedback = value;
    }
    #[getter]
    fn horizon(&self) -> f64 {
        self.inner.horizon
    }
    #[setter]
    fn set_horizon(&mut self, value: f64) {
        self.inner.horizon = value;
    }
    #[getter]
    fn pre_hold_velocity(&self) -> Option<XY> {
        self.inner.pre_hold_velocity.map(Into::into)
    }
    #[setter]
    fn set_pre_hold_velocity(&mut self, value: Option<XY>) {
        self.inner.pre_hold_velocity = value.map(Into::into);
    }

    #[pyo3(signature=(dt,speed,*,opening))]
    fn forecast_time(
        &mut self,
        py: Python<'_>,
        dt: f64,
        speed: f64,
        opening: bool,
    ) -> PyResult<f64> {
        let mut device = self
            .device
            .as_ref()
            .map(|d| d.try_borrow_mut(py))
            .transpose()?;
        let response = device.as_mut().map(|d| d.timing(py, opening)).transpose()?;
        self.inner
            .forecast_time(response, dt, speed, opening)
            .map_err(error)
    }

    fn carry(
        &mut self,
        py: Python<'_>,
        velocity: XY,
        swimming_s: f64,
        dt: f64,
        max_lead: f64,
    ) -> PyResult<()> {
        let mut device = self
            .device
            .as_ref()
            .map(|d| d.try_borrow_mut(py))
            .transpose()?;
        let response = device.as_mut().map(|d| d.timing(py, true)).transpose()?;
        self.inner
            .carry(response, velocity.into(), swimming_s, dt, max_lead)
            .map_err(error)
    }

    fn _lost(&mut self) {
        self.inner.track(None, [0.; 2]);
        self.last = None;
    }

    // Receive the already-validated observation fields directly. Attribute
    // lookup and allocating a reticle-state String dominated stationary frames.
    #[allow(clippy::too_many_arguments)]
    fn _track(
        &mut self,
        obs: Py<PyAny>,
        shift: XY,
        frame_id: i64,
        captured_at: f64,
        track_epoch: i64,
        fish_xy: XY,
        reticle_xy: XY,
        trial: Option<&Bound<'_, PyAny>>,
        min_speed: f64,
        max_lead: f64,
    ) -> PyResult<Option<(XY, f64, Option<XY>)>> {
        let current = petit_game::FlickObservation {
            frame_id,
            captured_at,
            track_epoch,
            fish_xy: fish_xy.into(),
            reticle_xy: reticle_xy.into(),
            association_valid: true,
            red: false,
        };
        let step = self.inner.track(Some(current), shift.into());
        self.last = Some(obs);
        let Some(step) = step else { return Ok(None) };
        if let Some(trial) = trial {
            self.advance_step(trial, step, min_speed, max_lead)?;
            Ok(None)
        } else {
            Ok(Some((
                step.origin.into(),
                step.dt,
                step.patrol_velocity.map(Into::into),
            )))
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature=(trial,origin,current,dt,*,min_speed,max_lead,patrol_velocity=None,opening=false))]
    fn advance(
        &mut self,
        trial: &Bound<'_, PyAny>,
        origin: XY,
        current: XY,
        dt: f64,
        min_speed: f64,
        max_lead: f64,
        patrol_velocity: Option<XY>,
        opening: bool,
    ) -> PyResult<()> {
        let step = PondStep {
            origin: origin.into(),
            current: current.into(),
            dt,
            patrol_velocity: patrol_velocity.map(Into::into),
            opening,
        };
        self.advance_step(trial, step, min_speed, max_lead)
    }
}

impl Motion {
    fn advance_step(
        &mut self,
        trial: &Bound<'_, PyAny>,
        step: PondStep,
        min_speed: f64,
        max_lead: f64,
    ) -> PyResult<()> {
        let py = trial.py();
        let pending_at = if step.dt > POND_MAX_INTERVAL
            && self.device.is_some()
            && self.inner.first_at.is_some()
        {
            let pending = trial.getattr(pyo3::intern!(py, "pending"))?;
            if pending.is_none() {
                None
            } else {
                Some(
                    pending
                        .getattr("before")?
                        .getattr("captured_at")?
                        .extract()?,
                )
            }
        } else {
            None
        };
        let mut device = self
            .device
            .as_ref()
            .map(|d| d.try_borrow_mut(py))
            .transpose()?;
        let response = if let Some(d) = &mut device
            && pending_at.is_some()
            && pending_at == self.inner.first_at
        {
            d.sync_delays(py)?;
            Some(&d.inner)
        } else {
            None
        };
        let Some(movement) = self.inner.measure(step, min_speed, response, pending_at) else {
            return Ok(());
        };
        let (calibration, size) = calibration(trial)?;
        let response = device
            .as_mut()
            .map(|d| d.timing(py, step.opening))
            .transpose()?;
        self.inner
            .project(movement, &calibration, size.into(), max_lead, response)
            .map_err(error)
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Response>()?;
    m.add_class::<Motion>()?;
    m.add_function(wrap_pyfunction!(pond_remaining_fraction, m)?)?;
    m.add_function(wrap_pyfunction!(pond_packet_size, m)?)?;
    m.add_function(wrap_pyfunction!(pond_sweep, m)?)?;
    m.add("POND_MAX_SPEED", POND_MAX_SPEED)?;
    m.add("POND_MAX_INTERVAL", POND_MAX_INTERVAL)?;
    let ranges = |[a, b, c]: [[f64; 2]; 3]| (XY::from(a), XY::from(b), XY::from(c));
    m.add("SWIM_SECONDS", ranges(SWIM_SECONDS))?;
    m.add("REST_SECONDS", ranges(REST_SECONDS))?;
    Ok(())
}
