use crate::{creature::CreatureCatalog, species::badge};
use petit_task::harvest::{Badge, Hit, Materials, Observation, Resident, Slot};
use pyo3::{exceptions::PyValueError, prelude::*};
use std::collections::{HashMap, HashSet};

type Rect = [i32; 4];
type Ocr = (String, f64, Rect);
type Reading = (String, &'static str, &'static str, bool, bool);
type Flags = (Option<String>, bool);

fn slot((label, friend): Flags) -> Slot {
    let observed = badge(label.as_deref());
    let promote = observed.filter(|tier| Some(tier.label()) == label.as_deref());
    Slot {
        friend,
        badge: Badge { observed, promote },
    }
}

fn hits(data: &[Ocr]) -> Vec<Hit<'_>> {
    data.iter()
        .map(|(text, score, rect)| Hit {
            text,
            score: *score,
            rect: *rect,
        })
        .collect()
}

fn reading(o: Observation<'_>) -> Reading {
    (
        o.species.name.into(),
        o.species.kind.label(),
        o.species.rarity.label(),
        o.radiant,
        o.is_new,
    )
}

#[pyclass(frozen, module = "maapetit._native")]
pub(super) struct HarvestReader {
    catalog: Py<CreatureCatalog>,
    materials: Materials,
}

impl HarvestReader {
    fn reader(&self) -> Resident<'_> {
        Resident {
            catalog: &self.catalog.get().0,
            materials: &self.materials,
        }
    }
}

#[pymethods]
impl HarvestReader {
    #[new]
    fn new(
        catalog: Py<CreatureCatalog>,
        names: HashSet<String>,
        aliases: HashMap<String, String>,
    ) -> PyResult<Self> {
        let materials =
            Materials::new(names, aliases).map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(Self { catalog, materials })
    }

    fn dialogue(&self, lines: Vec<String>) -> Option<Reading> {
        let lines: Vec<_> = lines
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        self.reader().dialogue(&lines).map(reading)
    }

    fn rows(
        &self,
        data: Vec<Ocr>,
        roi: Rect,
        min: f64,
        flags: [Flags; 2],
    ) -> (Vec<Reading>, String, Option<Reading>) {
        let rows = self.reader().rows(&hits(&data), roi, min, flags.map(slot));
        (
            rows.observations.into_iter().map(reading).collect(),
            rows.bottom_raw,
            rows.bottom.map(reading),
        )
    }
}
