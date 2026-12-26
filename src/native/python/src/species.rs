use petit_task::{FishRarity, FishSpecies};
use pyo3::prelude::*;

type CatalogRow = (&'static str, Option<&'static str>, Vec<&'static str>);

#[pyfunction]
fn fish_catalog() -> Vec<CatalogRow> {
    FishSpecies::all()
        .iter()
        .map(|fish| {
            (
                fish.name,
                fish.rarity.map(FishRarity::label),
                fish.aliases().collect(),
            )
        })
        .collect()
}

pub(super) fn badge(label: Option<&str>) -> Option<FishRarity> {
    let label = label?.trim();
    [FishRarity::Gold, FishRarity::Purple, FishRarity::Normal]
        .into_iter()
        .find(|rarity| rarity.label().eq_ignore_ascii_case(label))
}

#[pyfunction]
fn fish_rarity(name: &str) -> Option<&'static str> {
    FishSpecies::lookup(name)?.rarity.map(FishRarity::label)
}

#[pyfunction]
fn rare_catch(name: &str, observed: Option<&str>) -> Option<&'static str> {
    FishSpecies::rare_catch(name, badge(observed)).map(FishRarity::label)
}

#[pyfunction]
fn clipped_fish(text: &str, observed: Option<&str>) -> Option<&'static str> {
    FishSpecies::from_toast(text, badge(observed)).map(|fish| fish.name)
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("FISH_GLYPHS", FishSpecies::GLYPHS)?;
    m.add_function(wrap_pyfunction!(fish_catalog, m)?)?;
    m.add_function(wrap_pyfunction!(fish_rarity, m)?)?;
    m.add_function(wrap_pyfunction!(rare_catch, m)?)?;
    m.add_function(wrap_pyfunction!(clipped_fish, m)?)
}
