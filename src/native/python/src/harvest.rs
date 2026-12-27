use crate::{creature::CreatureCatalog, species::badge};
use petit_task::{
    CatchMarks as Marks, HarvestBadge as Badge, HarvestDecision as Decision, HarvestHit as Hit,
    HarvestMaterials as Materials, HarvestObservation as Observation, HarvestSlot as Slot,
    HarvestWatcher as Watcher, RecentCatch as Recent, ResidentHarvest as Resident,
    ToastSignature as Signature,
};
use pyo3::{
    buffer::{Element, PyBuffer},
    types::{PyBytes, PyList},
};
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

// The frame classifier emits canonical labels or an unknown result.
// Public OCR extraction additionally accepts a case-insensitive clipping hint.
fn detected_slot(flags: Flags) -> Slot {
    let mut detected = slot(flags);
    detected.badge.observed = detected.badge.promote;
    detected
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
            .map(|s| petit_task::trim_ocr(s))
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
    ) -> (Vec<Reading>, String, Option<usize>) {
        let rows = self.reader().rows(&hits(&data), roi, min, flags.map(slot));
        (
            rows.observations.into_iter().map(reading).collect(),
            rows.bottom_raw,
            rows.bottom_index,
        )
    }
}

type Input = (Vec<Ocr>, Rect, f64);
type Mask<'a> = ([usize; 2], &'a [u8]);

#[pyclass(module = "maapetit._native")]
#[derive(Default)]
pub(super) struct HarvestWatcher {
    state: Watcher,
}

// Session, account and timestamp remain writable by the ledger. Read the
// original objects only when needed, never keep a second owner history.
fn recent(record: Bound<'_, PyAny>) -> PyResult<Recent> {
    Ok(Recent {
        name: record.getattr("name")?.extract()?,
        kind: record.getattr("kind")?.extract()?,
        session: record.getattr("session_id")?.extract()?,
        marks: Marks {
            radiant: record.getattr("radiant_marked")?.extract()?,
            is_new: record.getattr("new_marked")?.extract()?,
        },
    })
}

fn mask_bytes<'py, T>(py: Python<'py>, strip: PyBuffer<T>) -> PyResult<Bound<'py, PyBytes>>
where
    T: Element + Copy + PartialOrd + From<u8> + std::ops::Sub<Output = T>,
{
    let &[height, width, channels] = strip.shape() else {
        return Err(PyValueError::new_err("expected H×W×C strip"));
    };
    if width == 0
        || channels == 0
        || width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(channels))
            != Some(strip.item_count())
    {
        return Err(PyValueError::new_err("invalid toast strip"));
    }
    // Copy the sampled rows while Python owns the capture buffer.
    let pixels = strip.to_vec(py)?;
    let cols = width.div_ceil(2);
    PyBytes::new_with(py, cols * height, |mask| {
        for (row, out) in pixels
            .chunks_exact(width * channels)
            .zip(mask.chunks_exact_mut(cols))
        {
            for (pixel, sample) in row.chunks_exact(channels).step_by(2).zip(out) {
                *sample = u8::from(petit_task::toast_glyph(pixel.iter().copied()));
            }
        }
        Ok(())
    })
}

#[pymethods]
impl HarvestWatcher {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    #[classattr]
    const TOAST_RESET_GRACE: f64 = petit_task::TOAST_RESET_GRACE.as_secs_f64();
    #[classattr]
    const BOTTOM_REEMIT_GUARD: f64 = petit_task::BOTTOM_REEMIT_GUARD.as_secs_f64();
    #[classattr]
    const RECENT_CATCH_WINDOW: f64 = petit_task::RECENT_CATCH_WINDOW.as_secs_f64();
    #[classattr]
    const FISH_SUPPRESS_WINDOW: f64 = petit_task::FISH_SUPPRESS_WINDOW;
    #[classattr]
    const DIALOGUE_DEDUP_WINDOW: f64 = petit_task::DIALOGUE_DEDUP_WINDOW;

    #[staticmethod]
    fn mask<'py>(frame: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
        if let Ok(bytes) = PyBuffer::<u8>::get(frame) {
            mask_bytes(frame.py(), bytes)
        } else {
            mask_bytes(frame.py(), PyBuffer::<f64>::get(frame)?)
        }
    }

    fn begin(&mut self, now: f64, records: &Bound<'_, PyList>) -> PyResult<()> {
        self.state.prune(now);
        for i in (0..records.len()).rev() {
            let time = records.get_item(i)?.getattr("ts")?.extract::<f64>()?;
            if (now - time)
                .partial_cmp(&Self::RECENT_CATCH_WINDOW)
                .is_none_or(|o| o.is_gt())
            {
                records.del_item(i)?;
            }
        }
        Ok(())
    }

    fn suppress_fish(&mut self, name: Option<&str>, now: f64) {
        self.state.suppress(name, now)
    }

    fn reset_dialogue_sig(&mut self) {
        self.state.reset_dialogue()
    }

    fn visible_toast(&mut self, score: f64, now: f64) -> bool {
        let visible = score.partial_cmp(&0.).is_none_or(|v| v.is_gt());
        self.state.visible_toast(visible, now);
        visible
    }

    fn read_toast(&mut self, flags: [Flags; 2], mask: Option<Mask<'_>>) -> PyResult<bool> {
        let mask = if let Some((shape, data)) = mask {
            if shape[0].checked_mul(shape[1]) != Some(data.len()) {
                return Err(PyValueError::new_err("mask shape mismatch"));
            }
            Some(Signature::pack(shape, data.iter().map(|&b| b != 0)))
        } else {
            None
        };
        Ok(self.state.read_toast(flags.map(detected_slot), mask))
    }

    fn toast(
        &mut self,
        reader: &HarvestReader,
        input: Input,
        flags: [Flags; 2],
        now: f64,
    ) -> Vec<Reading> {
        let (data, roi, min) = input;
        let rows = reader
            .reader()
            .rows(&hits(&data), roi, min, flags.map(detected_slot));
        self.state
            .accept(rows, now)
            .into_iter()
            .map(reading)
            .collect()
    }

    fn read_dialogue(&self, signed: bool, changed: bool) -> bool {
        self.state.read_dialogue(signed, changed)
    }

    fn dialogue(
        &mut self,
        reader: &HarvestReader,
        input: Input,
        signed: bool,
        now: f64,
        records: &Bound<'_, PyList>,
    ) -> PyResult<Option<(Reading, Option<usize>)>> {
        let (data, roi, min) = input;
        let observation = reader.reader().dialogue_hits(&hits(&data), roi, min);
        let history = if observation.is_some() {
            records.iter().map(recent).collect::<PyResult<Vec<_>>>()?
        } else {
            vec![]
        };
        let decision = self.state.dialogue(signed, observation, now, &history);
        let (Some(mut o), Some(decision)) = (observation, decision) else {
            return Ok(None);
        };
        match decision {
            Decision::Record => Ok(Some((reading(o), None))),
            Decision::Upgrade { index, extra } => {
                let owner = records.get_item(index)?;
                if extra.radiant {
                    owner.setattr("radiant_marked", true)?;
                }
                if extra.is_new {
                    owner.setattr("new_marked", true)?;
                }
                o.radiant = extra.radiant;
                o.is_new = extra.is_new;
                Ok(Some((reading(o), Some(index))))
            }
        }
    }
}
