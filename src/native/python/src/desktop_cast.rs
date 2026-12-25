use petit_game::pc::verification::{Escape, Verify};
use petit_task::target::{Action, Outcome, Reporting, Target};
use pyo3::{exceptions::PyValueError, prelude::*};

fn action(value: Result<Action, &'static str>) -> PyResult<&'static str> {
    Ok(match value.map_err(PyValueError::new_err)? {
        Action::Aim => "aim",
        Action::Reel => "reel",
        Action::Eat => "eat",
        Action::Refresh => "refresh",
        Action::Record => "record",
        Action::Adapt => "adapt",
        Action::Search => "search",
        Action::SaveLoss => "save_loss",
        Action::Lost => "lost",
        Action::Done => "done",
        Action::Stop => "stop",
        Action::Deadline => "deadline",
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
            "stopped" => Outcome::Stopped,
            "cancelled" if matches!(reason, Some("duration_reached" | "no_catch_reached")) => {
                Outcome::Deadline
            }
            "cancelled" => Outcome::Cancelled,
            "stamina" => Outcome::Stamina,
            "hit_cast" | "fallback_cast" => Outcome::Released,
            _ => return Err(PyValueError::new_err("invalid aim status")),
        };
        action(self.0.observe(outcome, stopped))
    }

    #[pyo3(signature=(status, *, stopped=false, has_frame=false))]
    fn reel(&mut self, status: &str, stopped: bool, has_frame: bool) -> PyResult<&'static str> {
        action(self.0.observe(
            match status {
                "stopped" => Outcome::Stopped,
                "caught" => Outcome::Caught { stopped },
                "loss" => Outcome::Loss { has_frame },
                "stamina" => Outcome::Stamina,
                "deadline" => Outcome::Deadline,
                "network" => Outcome::Network,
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
