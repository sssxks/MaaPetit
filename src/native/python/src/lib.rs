mod audio;
mod creature;
mod desktop_cast;
mod desktop_navigation;
mod dishes;
mod fishing;
mod flick;
mod grid;
mod harvest;
mod inference;
mod placement;
mod plan;
mod pond;
mod recast;
mod species;
mod vision;
#[cfg(windows)]
mod wasapi;

use petit_flower::{Point, Shape};
use std::collections::HashMap;

use petit_flower::Inventory;
use pyo3::{
    exceptions::PyException,
    prelude::*,
    types::{IntoPyDict, PyDict},
};

pyo3::create_exception!(_native, PlacementError, PyException);

#[pyfunction]
fn flower_inventory<'py>(
    stacks: &Bound<'py, PyAny>,
    required: Option<Vec<(String, u64)>>,
) -> PyResult<Bound<'py, PyDict>> {
    let mut inventory = Inventory::new(required.as_deref());
    for item in stacks.try_iter()? {
        let (name, bud, count) = item?.extract()?;
        inventory
            .observe(name, bud, count)
            .map_err(PlacementError::new_err)?;
    }
    inventory
        .totals()
        .map_err(PlacementError::new_err)?
        .into_py_dict(stacks.py())
}

#[pyfunction]
fn select_flower(wanted: Vec<String>, page: Vec<(String, Option<u32>)>) -> Option<usize> {
    petit_flower::select(wanted.iter().map(String::as_str), &page)
}

#[pyfunction]
fn corner_indices(rows: usize, cols: usize) -> PyResult<Vec<usize>> {
    Ok(Shape::new(rows, cols)
        .map_err(PlacementError::new_err)?
        .corners()
        .collect())
}

#[pyfunction]
fn align_to_corners(
    mut points: Vec<Point>,
    rows: usize,
    cols: usize,
    measured: HashMap<usize, Point>,
) -> PyResult<Vec<Point>> {
    Shape::new(rows, cols)
        .and_then(|shape| shape.align(&mut points, &measured))
        .map_err(PlacementError::new_err)?;
    Ok(points)
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let [x, y] = petit_hud::ROD_BUTTON;
    m.add("ROD_BUTTON", (x, y))?;
    m.add("RED_HOLD_S", petit_task::PULSE_MS as f64 / 1000.)?;
    m.add("RED_RELEASE_S", petit_task::RELEASE_MS as f64 / 1000.)?;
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
    m.add_class::<fishing::BiteWait>()?;
    m.add_class::<fishing::FishingReel>()?;
    m.add_class::<fishing::FishingHud>()?;
    m.add_class::<fishing::FishingCast>()?;
    m.add_class::<fishing::TargetLock>()?;
    m.add_function(wrap_pyfunction!(select_flower, m)?)?;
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
    m.add_function(wrap_pyfunction!(corner_indices, m)?)?;
    m.add_function(wrap_pyfunction!(align_to_corners, m)?)?;
    m.add("PlacementError", m.py().get_type::<PlacementError>())?;
    m.add_function(wrap_pyfunction!(flower_inventory, m)?)
}
