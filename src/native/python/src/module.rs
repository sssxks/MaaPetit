#[cfg(windows)]
use super::wasapi;
use super::{
    adaptive, audio, bite, creature, desktop_cast, desktop_navigation, dishes, fishing, flick,
    flower, grid, harvest, inference, placement, plan, pond, recast, shadow, species, vision,
};
use pyo3::prelude::*;

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("RED_HOLD_S", petit_task::PULSE_MS as f64 / 1000.)?;
    m.add("RED_RELEASE_S", petit_task::RELEASE_MS as f64 / 1000.)?;
    adaptive::register(m)?;
    bite::register(m)?;
    desktop_cast::register(m)?;
    dishes::register(m)?;
    flick::register(m)?;
    pond::register(m)?;
    #[cfg(windows)]
    wasapi::register(m)?;
    m.add_class::<audio::KnockDetector>()?;
    m.add_class::<audio::KnockStream>()?;
    m.add_class::<audio::KnockTimer>()?;
    m.add_class::<audio::AudioResampler>()?;
    m.add_class::<audio::AudioTimeline>()?;
    m.add_function(wrap_pyfunction!(audio::audio_mono, m)?)?;
    m.add_function(wrap_pyfunction!(audio::audio_wave_is_float, m)?)?;
    m.add_class::<inference::CompiledModel>()?;
    m.add_class::<fishing::CatchWatch>()?;
    m.add_class::<fishing::BiteWait>()?;
    m.add_class::<fishing::FishingReel>()?;
    m.add_class::<shadow::ShadowSensitivity>()?;
    m.add_class::<fishing::TargetLock>()?;
    desktop_navigation::register(m)?;
    grid::register(m)?;
    vision::register(m)?;
    plan::register(m)?;
    recast::register(m)?;
    m.add_class::<creature::CreatureCatalog>()?;
    m.add_class::<harvest::HarvestReader>()?;
    m.add_class::<harvest::HarvestWatcher>()?;
    species::register(m)?;
    placement::register(m)?;
    flower::register(m)
}
