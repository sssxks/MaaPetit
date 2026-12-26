use petit_task::{Cast, CastAction, CastObservation};
use pyo3::{exceptions::PyValueError, prelude::*};

#[pyclass]
pub struct TargetLock(petit_game::Sightings);

#[pymethods]
impl TargetLock {
    #[new]
    fn new() -> Self {
        Self(Default::default())
    }

    #[getter]
    fn pending(&self) -> bool {
        self.0.pending()
    }

    fn track(&mut self, points: Vec<[f32; 3]>) -> Option<(usize, &'static str)> {
        use petit_game::Approach;
        let (index, approach) = self.0.track(&points)?;
        Some((
            index,
            match approach {
                Approach::Distant => "distant",
                Approach::Watch => "watch",
                Approach::Brake => "brake",
                Approach::Verify => "verify",
            },
        ))
    }

    fn reset(&mut self) {
        self.0.reset();
    }
}

#[pyclass(frozen)]
pub struct FishingHud(petit_hud::FishingObservation);

#[pymethods]
impl FishingHud {
    #[new]
    fn new(bgra: &[u8]) -> PyResult<Self> {
        petit_hud::observe_fishing(bgra)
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
    fn aligned(ring: [f64; 2], fish: Vec<[f64; 2]>) -> bool {
        petit_hud::aligned(ring, &fish)
    }

    #[staticmethod]
    fn drag(point: [i32; 2], ring: [f64; 2], fish: Vec<[f64; 2]>) -> Option<(i32, i32)> {
        petit_hud::drag(point, ring, &fish).map(Into::into)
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
        let obs = CastObservation {
            ready: hud.0.ready,
            line_out: hud.0.line_out,
            bite: hud.0.bite,
            reel: hud.0.reel,
            red: hud.0.red,
            fish,
            hit,
        };
        match self.0.step(now_ms, obs, held, since_input_ms) {
            CastAction::Aim => "aim",
            CastAction::Adjust => "adjust",
            CastAction::Release => "release",
            CastAction::Wait => "wait",
            CastAction::Hold => "hold",
            CastAction::Rest => "rest",
            CastAction::NotReady => "not_ready",
            CastAction::NoFish => "no_fish",
            CastAction::NoBite => "no_bite",
            CastAction::Cancelled => "cancelled",
            CastAction::NoReel => "no_reel",
            CastAction::Finished => "finished",
            CastAction::Timeout => "timeout",
        }
    }
}

#[pyclass]
pub struct FishingReel(petit_task::Reel);

#[pymethods]
impl FishingReel {
    #[new]
    fn new() -> Self {
        Self(Default::default())
    }

    #[getter]
    fn pending(&self) -> bool {
        self.0.pending()
    }

    fn observe_idle(&mut self, idle: bool) -> bool {
        self.0.observe_idle(idle)
    }

    #[getter]
    fn events(&self) -> u32 {
        self.0.tension().events()
    }

    #[getter]
    fn active(&self) -> bool {
        self.0.tension().active()
    }

    fn clear(&mut self) {
        self.0.tension_mut().clear();
    }

    fn sample(
        &mut self,
        now: f64,
        red: bool,
        held: f64,
        pulse: f64,
        heartbeat: Option<f64>,
    ) -> &'static str {
        use petit_task::Pull;
        match self
            .0
            .tension_mut()
            .sample(now, red, held, pulse, heartbeat)
        {
            Pull::Hold => "hold",
            Pull::RedEntry => "entry",
            Pull::RedPulse => "pulse",
            Pull::Heartbeat => "heartbeat",
        }
    }
}

#[pyclass]
pub struct BiteWait(petit_task::BiteWait);

#[pymethods]
impl BiteWait {
    #[new]
    fn new(timeout_s: f64) -> Self {
        Self(petit_task::BiteWait::new(timeout_s))
    }

    #[getter]
    fn idle_frames(&self) -> u8 {
        self.0.idle_frames()
    }

    fn reset_idle(&mut self) {
        self.0.reset_idle();
    }

    fn check_idle(&self, elapsed_s: f64) -> bool {
        self.0.check_idle(elapsed_s)
    }

    fn step(&mut self, elapsed_s: f64, bite: bool, idle: bool) -> &'static str {
        use petit_task::BiteAction;
        match self.0.step(elapsed_s, bite, idle) {
            BiteAction::Wait => "wait",
            BiteAction::Hook => "hook",
            BiteAction::Cancelled => "cancelled",
            BiteAction::Timeout => "timeout",
        }
    }
}
