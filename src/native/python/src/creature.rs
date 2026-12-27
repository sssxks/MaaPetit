use super::species::badge;
use petit_task::{CreatureCatalog as Catalog, CreatureKind as Kind, harvest_aliases};
use pyo3::prelude::*;
use std::collections::HashMap;

#[pyclass(frozen, module = "maapetit._native")]
pub(super) struct CreatureCatalog(pub(super) Catalog);

type Aliases = HashMap<String, &'static str>;

fn allowed(kinds: Option<Vec<String>>) -> impl Fn(Kind) -> bool {
    move |kind| {
        kinds
            .as_ref()
            .is_none_or(|names| names.iter().any(|n| n == kind.label()))
    }
}

#[pymethods]
impl CreatureCatalog {
    #[new]
    fn new(materials: Vec<(String, String, u8)>) -> Self {
        Self(Catalog::materials(materials))
    }

    #[staticmethod]
    fn aliases() -> (Aliases, Aliases, Aliases) {
        let a = harvest_aliases();
        (a.traditional.clone(), a.chinese.clone(), a.english.clone())
    }

    #[staticmethod]
    fn is_creature_category(category: &str) -> bool {
        Kind::material(category).is_some()
    }

    fn entries(&self) -> Vec<(&str, &'static str, &'static str)> {
        self.0
            .entries()
            .map(|e| (e.name, e.kind.label(), e.rarity.label()))
            .collect()
    }

    fn lookup(&self, name: &str) -> Option<&str> {
        self.0.lookup(name).map(|e| e.name)
    }

    fn clipped(
        &self,
        name: &str,
        observed: Option<&str>,
        kinds: Option<Vec<String>>,
    ) -> Option<&str> {
        self.0
            .clipped(name, badge(observed), allowed(kinds))
            .map(|e| e.name)
    }

    fn tail(&self, text: &str, kinds: Option<Vec<String>>) -> Option<&str> {
        self.0.tail(text, allowed(kinds)).map(|e| e.name)
    }

    fn in_text(&self, text: &str, rightmost: bool, kinds: Option<Vec<String>>) -> Option<&str> {
        self.0
            .in_text(text, rightmost, allowed(kinds))
            .map(|e| e.name)
    }

    fn in_english(&self, text: &str, kinds: Option<Vec<String>>) -> Option<&str> {
        self.0.in_english(text, allowed(kinds)).map(|e| e.name)
    }
}
