mod cards;
mod digits;
mod grid;
mod inventory;
mod mask;
#[cfg(feature = "npz")]
pub mod npz;
mod placement;
mod plan;
mod vision;

pub use cards::Atlas;
pub use digits::Digits;
pub use grid::{Grid, Point, Shape, Vector, Visibility};
pub use inventory::{Inventory, select};
pub use mask::{Bounds, components};
pub use placement::{
    Action, Drag, Event, Observation, Outcome, PREVIEW_RETRIES, Placement, Stack, Tile, place,
};
pub use plan::{
    Checkpoint, INVALID_CONFIRMED, INVALID_PENDING, INVALID_RESERVE, Resume, recover, requirements,
};
pub use vision::{Frame, Occlusion, drop_visible, preview_center, preview_radius};

use std::collections::HashSet;

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub name: String,
    pub col: usize,
    pub row: usize,
}

pub const INVALID_LAYOUT: &str = "排阵数据或花色无效，请重新计算。";
pub const INVALID_TERRAIN: &str = "地形数据与阵型尺寸不一致，请重新计算。";

pub fn targets(
    rows: usize,
    cols: usize,
    cells: Vec<Option<String>>,
    names: &HashSet<String>,
    obstacles: &[bool],
) -> Result<Vec<Target>, &'static str> {
    if grid::Shape::new(rows, cols)?.area() != cells.len()
        || cells.iter().flatten().any(|name| !names.contains(name))
    {
        return Err(INVALID_LAYOUT);
    }
    if !obstacles.is_empty() && obstacles.len() != cells.len() {
        return Err(INVALID_TERRAIN);
    }
    let mut targets = Vec::new();
    for (i, cell) in cells.into_iter().enumerate() {
        if let Some(name) = cell
            && !obstacles.get(i).copied().unwrap_or(false)
        {
            targets.push(Target {
                name,
                col: i % cols,
                row: i / cols,
            });
        }
    }
    if targets.is_empty() {
        return Err("当前阵型没有需要摆放的花。");
    }
    Ok(targets)
}
