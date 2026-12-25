use super::{PlacementError, plan::PyTarget};
use petit_flower::placement::{self, Drag, Observation, Outcome, PREVIEW_RETRIES, Stack, Tile};
use pyo3::prelude::*;
use std::num::NonZeroU32;

pyo3::create_exception!(_native, UnreadablePreview, PlacementError);

#[pyfunction]
fn place_flower(
    target: &PyTarget,
    bud: bool,
    before: NonZeroU32,
    drag: &Bound<'_, PyAny>,
    recall: &Bound<'_, PyAny>,
    observe: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let target = &target.0;
    let mut tile = Tile::Unchanged;
    let result = placement::place::<PyErr>(
        before,
        |retry| {
            let (blocked, released): (Option<bool>, bool) = drag.call1((retry,))?.extract()?;
            Ok(match (blocked, released) {
                (Some(false), true) => Drag::Released,
                (Some(true), false) => Drag::Blocked,
                (None, false) => Drag::Unreadable,
                (Some(false), false) => Drag::Cancelled,
                // Never allow a retry if the input backend reports an unexpected release.
                (_, true) => {
                    return Err(PlacementError::new_err(
                        "未确认可放框时已松开，请核对该格。",
                    ));
                }
            })
        },
        || recall.call0().map(|_| ()),
        |attempt| {
            let (changed, present, count): (Option<bool>, bool, Option<u32>) =
                observe.call1((attempt,))?.extract()?;
            tile = match changed {
                None => Tile::Covered,
                Some(true) => Tile::Changed,
                Some(false) => Tile::Unchanged,
            };
            let stack = match (present, count) {
                (false, _) => Stack::Missing,
                (true, None) => Stack::Unreadable,
                (true, Some(n)) => Stack::visible(n),
            };
            Ok(Observation { tile, stack })
        },
    )?;
    match result {
        Outcome::Placed => Ok(true),
        Outcome::Skipped => Ok(false),
        Outcome::Cancelled => Err(PlacementError::new_err(format!(
            "{}已取消拖动{}。",
            target.label(),
            target.name
        ))),
        Outcome::NoPreview => Err(UnreadablePreview::new_err(format!(
            "{}重试 {PREVIEW_RETRIES} 次后仍无法确认红框或绿框，已收回{}。",
            target.label(),
            target.name
        ))),
        Outcome::Unconfirmed { remaining } => {
            let evidence = match tile {
                Tile::Covered => "已确认绿色可放框",
                Tile::Changed => "目标格已变化",
                Tile::Unchanged => "未见目标格变化",
            };
            let qty = remaining.map_or_else(|| "未读到".to_owned(), |v| v.to_string());
            let kind = if bud { "花苞" } else { "花株" };
            Err(PlacementError::new_err(format!(
                "{}的{}落位未确认，{evidence}，{kind}库存 {before} → {qty}。未重试拖放，请核对该格。",
                target.label(),
                target.name
            )))
        }
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("MAX_PREVIEW_RETRIES", PREVIEW_RETRIES)?;
    m.add("UnreadablePreview", m.py().get_type::<UnreadablePreview>())?;
    m.add_function(wrap_pyfunction!(place_flower, m)?)
}
