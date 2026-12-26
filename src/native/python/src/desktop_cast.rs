mod probe;

use std::num::NonZeroU32;

use petit_game::{
    CenterNudge, CenterTarget, Centering, Escape, GainObservation, ReticleCalibration,
    ReticleResponse, Verify, reticle_chunks,
};
use petit_task::{Reporting, Target, TargetAction, TargetOutcome};
use pyo3::{buffer::PyBuffer, exceptions::PyValueError, prelude::*};

fn action(value: Result<TargetAction, &'static str>) -> PyResult<&'static str> {
    Ok(match value.map_err(PyValueError::new_err)? {
        TargetAction::Aim => "aim",
        TargetAction::Reel => "reel",
        TargetAction::Eat => "eat",
        TargetAction::Refresh => "refresh",
        TargetAction::Record => "record",
        TargetAction::Adapt => "adapt",
        TargetAction::Search => "search",
        TargetAction::SaveLoss => "save_loss",
        TargetAction::Lost => "lost",
        TargetAction::Done => "done",
        TargetAction::Stop => "stop",
        TargetAction::Deadline => "deadline",
    })
}

#[pyclass]
struct FishingTarget(Target);

#[pymethods]
impl FishingTarget {
    #[new]
    fn new(retrying_range: bool) -> Self {
        Self(Target::new(retrying_range, Reporting::Adaptive))
    }

    #[getter]
    fn recast_used(&self) -> bool {
        self.0.recast_used()
    }

    #[getter]
    fn counted(&self) -> bool {
        self.0.counted()
    }

    #[getter]
    fn caught(&self) -> bool {
        self.0.caught()
    }

    fn aim(&mut self, status: &str, stopped: bool, reason: Option<&str>) -> PyResult<&'static str> {
        let outcome = match status {
            "stopped" => TargetOutcome::Stopped,
            "cancelled" if matches!(reason, Some("duration_reached" | "no_catch_reached")) => {
                TargetOutcome::Deadline
            }
            "cancelled" => TargetOutcome::Cancelled,
            "stamina" => TargetOutcome::Stamina,
            "hit_cast" | "fallback_cast" => TargetOutcome::Released,
            _ => return Err(PyValueError::new_err("invalid aim status")),
        };
        action(self.0.observe(outcome, stopped))
    }

    #[pyo3(signature=(status, *, stopped=false, has_frame=false))]
    fn reel(&mut self, status: &str, stopped: bool, has_frame: bool) -> PyResult<&'static str> {
        action(self.0.observe(
            match status {
                "stopped" => TargetOutcome::Stopped,
                "caught" => TargetOutcome::Caught { stopped },
                "loss" => TargetOutcome::Loss { has_frame },
                "stamina" => TargetOutcome::Stamina,
                "deadline" => TargetOutcome::Deadline,
                "network" => TargetOutcome::Network,
                _ => return Err(PyValueError::new_err("invalid reel status")),
            },
            false,
        ))
    }

    #[pyo3(signature=(*, stopped=false, expired=false))]
    fn advance(&mut self, stopped: bool, expired: bool) -> PyResult<&'static str> {
        action(self.0.advance(stopped, expired))
    }

    fn ate(&mut self, recovered: bool, stopped: bool) -> PyResult<&'static str> {
        action(self.0.ate(recovered, stopped))
    }

    fn found(&mut self, found: bool) -> PyResult<&'static str> {
        action(self.0.found(found))
    }
}

#[pyclass]
struct DesktopEscape(Escape);

#[pymethods]
impl DesktopEscape {
    #[new]
    fn new() -> Self {
        Self(Default::default())
    }
    fn due(&mut self, now: f64, start: f64) -> bool {
        self.0.due(now, start)
    }
    fn sample(&mut self, nearby: bool) -> bool {
        self.0.sample(nearby)
    }
}

#[pyclass]
struct DesktopVerify(Verify);

#[pymethods]
impl DesktopVerify {
    #[new]
    fn new() -> Self {
        Self(Default::default())
    }
    fn candidate<'py>(
        &self,
        target: &Bound<'py, PyAny>,
        fishes: &Bound<'py, PyAny>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        use crate::recast::{center, gold, nearest};

        let (reach, search) = self
            .0
            .search(center(target)?, gold(target)?)
            .ok_or_else(|| PyValueError::new_err("verification already complete"))?;
        nearest(fishes, search, Some(reach))
    }

    #[staticmethod]
    fn yaw(ocean_left: bool) -> i32 {
        Verify::yaw(ocean_left)
    }

    #[getter]
    fn delay(&self) -> PyResult<f64> {
        self.0
            .delay_ms()
            .map(|ms| ms as f64 / 1000.)
            .ok_or_else(|| PyValueError::new_err("verification already complete"))
    }

    fn observe(&mut self, matched: bool) -> PyResult<&'static str> {
        self.0.observe(matched).map_err(PyValueError::new_err)?;
        Ok(match self.0 {
            Verify::Settle => unreachable!(),
            Verify::Shift => "shift",
            Verify::Recheck => "recheck",
            Verify::Restore => "restore",
            Verify::Accepted => "accepted",
            Verify::Rejected => "rejected",
        })
    }
}

#[pyclass(name = "ReticleCalibration", module = "maapetit._native")]
#[derive(Default)]
struct Calibration(ReticleCalibration);

#[pymethods]
impl Calibration {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    fn clear(&mut self) {
        *self = Self::default();
    }

    fn learn(
        &mut self,
        gains: (f64, f64),
        sent: (i32, i32),
        travel: (i32, i32),
        flick: bool,
        direct: bool,
        red: bool,
    ) -> (Option<f64>, Option<f64>) {
        let sample = GainObservation {
            sent: sent.into(),
            travel: travel.into(),
            flick,
            direct,
            red,
        };
        self.0.learn(gains.into(), sample).into()
    }
}

#[pyfunction]
#[pyo3(signature = (dx, dy, *, max_dy_chunk=260, max_dx_chunk=None))]
fn split_reticle_move(
    dx: i32,
    dy: i32,
    max_dy_chunk: u32,
    max_dx_chunk: Option<u32>,
) -> PyResult<Vec<(i32, i32)>> {
    let limit = |n| {
        NonZeroU32::new(n).ok_or_else(|| PyValueError::new_err("chunk limits must be positive"))
    };
    let limits = [
        limit(max_dx_chunk.unwrap_or(u32::MAX))?,
        limit(max_dy_chunk)?,
    ];
    Ok(reticle_chunks([dx, dy], limits).map(Into::into).collect())
}

#[pyclass(name = "ReticleControl", module = "maapetit._native")]
struct Control(petit_game::ReticleControl);

#[pymethods]
impl Control {
    #[new]
    fn new(
        gains: (f64, f64),
        confidence: (u8, u8),
        calibrated: bool,
        flick: bool,
        chunks: u8,
    ) -> Self {
        Self(petit_game::ReticleControl {
            gains: gains.into(),
            confidence: confidence.into(),
            calibrated,
            flick,
            chunks,
        })
    }

    #[staticmethod]
    fn direct_confidence(error: (f64, f64), confidence: (u8, u8)) -> u8 {
        petit_game::ReticleControl::direct_confidence(error.into(), confidence.into())
    }

    #[staticmethod]
    fn response(
        gains: (f64, f64),
        sent: (i32, i32),
        travel: (i32, i32),
    ) -> Option<(f64, f64, f64)> {
        let r = ReticleResponse::measure(gains.into(), sent.into(), travel.into())?;
        Some((r.expected, r.actual, r.progress))
    }

    #[staticmethod]
    fn awaiting(sample: (f64, f64, f64), near: bool) -> bool {
        let (expected, actual, progress) = sample;
        ReticleResponse {
            expected,
            actual,
            progress,
        }
        .awaiting(near)
    }

    #[staticmethod]
    fn clamped(sample: (f64, f64, f64), near: bool, screen: f64) -> bool {
        let (expected, actual, progress) = sample;
        ReticleResponse {
            expected,
            actual,
            progress,
        }
        .clamped(near, screen)
    }

    fn probe(&self, sweep: ((f64, f64), f64, u8), ring: (f64, f64)) -> PyResult<(i32, i32)> {
        Ok(self.0.probe(probe::phase(sweep)?, ring.into()).into())
    }

    fn limits(&self, x: i32, y: i32) -> (i32, i32) {
        self.0.limits([x, y]).into()
    }

    #[pyo3(signature = (error, distance, red, center, direct_overrun, perspective))]
    fn approach(
        &self,
        error: (f64, f64),
        distance: f64,
        red: bool,
        center: bool,
        direct_overrun: Option<bool>,
        perspective: Option<(f64, f64, f64, f64)>,
    ) -> (i32, i32) {
        use petit_game::Correction;
        let correction = match direct_overrun {
            Some(overran) if distance > 75. => Correction::Direct { overran },
            _ if center => Correction::Center,
            _ => Correction::Track,
        };
        let passive = |dy: i32| match perspective {
            Some((relative_x, vertical_scale, gain, coupling)) if dy != 0 => {
                coupling * (relative_x * f64::from(dy) * vertical_scale / gain)
            }
            _ => 0.,
        };
        self.0
            .approach(error.into(), distance, red, correction, passive)
            .into()
    }
}

#[pyclass(name = "AimCamera", module = "maapetit._native")]
#[derive(Default)]
struct Camera {
    inner: petit_game::AimCamera,
    frame: Vec<u8>,
}

#[pymethods]
impl Camera {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    fn observe(&mut self, py: Python<'_>, frame: PyBuffer<u8>) -> PyResult<(f64, f64)> {
        // DailyRuntime captures a normalized view, including on wider monitors.
        // The capture pool can reuse its backing store on the next request.
        if frame.shape() != [720, 1280, 3] {
            return Ok(self.inner.observe(&[]).into());
        }
        self.frame.resize(frame.item_count(), 0);
        frame.copy_to_slice(py, &mut self.frame)?;
        Ok(py.detach(|| self.inner.observe(&self.frame)).into())
    }

    #[getter]
    fn last_step(&self) -> (f64, f64) {
        self.inner.last_step().into()
    }

    #[getter]
    fn move_shift(&self) -> (f64, f64) {
        self.inner.move_shift().into()
    }

    fn consume_fish_shift(&mut self) -> (f64, f64) {
        self.inner.consume_fish_shift().into()
    }

    fn mark_move_origin(&mut self) {
        self.inner.mark_move_origin();
    }
}

type Nudge = (Option<(f64, f64)>, f64, bool);

#[pyfunction]
fn verified_center(
    offset: [f64; 2],
    earlier: u32,
    tracked: bool,
    thresholds: [f64; 2],
    lead: Option<[f64; 2]>,
    pond_lead: Option<[f64; 2]>,
    pond_scale: Option<[f64; 2]>,
) -> Nudge {
    let target = match (lead, tracked) {
        (Some(offset), _) => CenterTarget::Moving(offset),
        (None, true) => CenterTarget::Stationary,
        _ => CenterTarget::Untracked,
    };
    let policy = Centering {
        thresholds,
        pond_scale,
    };
    match policy.plan(offset, target, earlier, pond_lead) {
        CenterNudge::Move { offset, fraction } => (Some(offset.into()), fraction, false),
        CenterNudge::KeepMoving => (None, 0., true),
        CenterNudge::Keep => (None, 0., false),
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    probe::register(m)?;
    m.add_function(wrap_pyfunction!(verified_center, m)?)?;
    m.add_class::<Camera>()?;
    m.add_class::<Control>()?;
    m.add_class::<Calibration>()?;
    m.add_function(wrap_pyfunction!(split_reticle_move, m)?)?;
    m.add_class::<FishingTarget>()?;
    m.add_class::<DesktopEscape>()?;
    m.add_class::<DesktopVerify>()
}
