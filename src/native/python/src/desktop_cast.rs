use petit_game::{Escape, Verify};
use petit_task::{Reporting, Target, TargetAction, TargetOutcome};
use pyo3::{exceptions::PyValueError, prelude::*};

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

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<FishingTarget>()?;
    m.add_class::<DesktopEscape>()?;
    m.add_class::<DesktopVerify>()
}
