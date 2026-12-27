use pyo3::prelude::*;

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
        match self.0.tension_mut().sample(now, red, held, pulse) {
            // Only the legacy desktop HDR guard requests blind releases.
            Pull::Hold if !red && heartbeat.is_some_and(|limit| held >= limit) => "heartbeat",
            Pull::Hold => "hold",
            Pull::RedEntry => "entry",
            Pull::RedPulse => "pulse",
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

#[pyclass]
pub struct CatchWatch(petit_task::CatchWatch);

#[pymethods]
impl CatchWatch {
    #[new]
    fn new(task: i64, started: f64, minutes: u32) -> Self {
        Self(petit_task::CatchWatch::new(task, started, minutes))
    }

    fn patrol(&mut self, now: f64) -> Option<String> {
        self.0.patrol(now)
    }

    fn caught(&mut self, now: f64) -> Option<String> {
        self.0.caught(now)
    }
}
