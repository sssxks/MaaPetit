use petit_hud::fishing;
use petit_task::coastal::{Action, Cast, Observation};
use pyo3::{exceptions::PyValueError, prelude::*};

#[pyclass(frozen)]
pub struct FishingHud(fishing::Observation);

#[pymethods]
impl FishingHud {
    #[new]
    fn new(bgra: &[u8]) -> PyResult<Self> {
        fishing::observe(bgra)
            .map(Self)
            .ok_or_else(|| PyValueError::new_err("expected a packed 1280x576 BGRA frame"))
    }

    #[getter]
    fn ready(&self) -> bool {
        self.0.ready
    }

    #[getter]
    fn bite(&self) -> bool {
        self.0.bite
    }

    #[getter]
    fn reel(&self) -> bool {
        self.0.reel
    }

    #[getter]
    fn red(&self) -> bool {
        self.0.red
    }
}

#[pyclass]
pub struct FishingCast(Cast);

#[pymethods]
impl FishingCast {
    #[staticmethod]
    fn drag(point: [i32; 2], ring: [f64; 2], fish: Vec<[f64; 2]>) -> Option<(i32, i32)> {
        petit_hud::aim::drag(point, ring, &fish).map(Into::into)
    }

    #[new]
    fn new() -> Self {
        Self(Cast::default())
    }

    #[pyo3(signature = (now_ms, hud, held, since_input_ms, *, fish=false, hit=false))]
    fn step(
        &mut self,
        now_ms: u64,
        hud: &FishingHud,
        held: bool,
        since_input_ms: u64,
        fish: bool,
        hit: bool,
    ) -> &'static str {
        let obs = Observation {
            ready: hud.0.ready,
            bite: hud.0.bite,
            reel: hud.0.reel,
            red: hud.0.red,
            fish,
            hit,
        };
        match self.0.step(now_ms, obs, held, since_input_ms) {
            Action::Aim => "aim",
            Action::Adjust => "adjust",
            Action::Release => "release",
            Action::Wait => "wait",
            Action::Hold => "hold",
            Action::Rest => "rest",
            Action::NotReady => "not_ready",
            Action::NoFish => "no_fish",
            Action::NoBite => "no_bite",
            Action::NoReel => "no_reel",
            Action::Finished => "finished",
            Action::Timeout => "timeout",
        }
    }
}
