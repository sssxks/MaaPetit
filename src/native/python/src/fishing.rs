use petit_task::fishing::{Reel, ReelAction};
use pyo3::prelude::*;

#[pyclass]
pub struct FishingReel(Reel);

#[pymethods]
impl FishingReel {
    #[new]
    fn new() -> Self {
        Self(Reel::default())
    }

    fn update(
        &mut self,
        elapsed_ms: u64,
        visible: bool,
        red: bool,
        held: bool,
        since_input_ms: u64,
    ) -> &'static str {
        match self
            .0
            .update(elapsed_ms, visible, red, held, since_input_ms)
        {
            ReelAction::Hold => "hold",
            ReelAction::Rest => "rest",
            ReelAction::Finished => "finished",
            ReelAction::NoReel => "no_reel",
            ReelAction::Timeout => "timeout",
        }
    }
}
