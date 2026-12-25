pub mod grid;
pub mod placement;
pub mod plan;

use std::collections::{HashMap, HashSet};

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
    obstacles: Option<&[bool]>,
) -> Result<Vec<Target>, &'static str> {
    if grid::Shape::new(rows, cols)?.area() != cells.len()
        || cells.iter().flatten().any(|name| !names.contains(name))
    {
        return Err(INVALID_LAYOUT);
    }
    let obstacles = obstacles.ok_or(INVALID_TERRAIN)?;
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

// A missing card is different from a visible card with an unreadable count.
#[derive(Default)]
enum Reading {
    #[default]
    Absent,
    Unreadable,
    Known(u32),
}

#[derive(Default)]
pub struct Inventory {
    flowers: HashMap<String, [Reading; 2]>,
    first_read: Vec<String>,
}

impl Inventory {
    pub fn observe(&mut self, name: String, bud: bool, count: Option<u32>) -> Result<(), String> {
        let stacks = self.flowers.entry(name.clone()).or_default();
        let first = !stacks.iter().any(|v| matches!(v, Reading::Known(_)));
        let slot = &mut stacks[usize::from(bud)];
        match (&*slot, count.filter(|&n| n != 0)) {
            (Reading::Known(old), Some(n)) if *old != n => {
                return Err(format!("{name}的两次库存读数不一致，请重新检测。"));
            }
            (Reading::Known(_), _) => (),
            (_, Some(n)) => {
                *slot = Reading::Known(n);
                if first {
                    self.first_read.push(name);
                }
            }
            (_, None) => *slot = Reading::Unreadable,
        }
        Ok(())
    }

    fn count(&self, name: &str) -> Option<u64> {
        let Some(stacks) = self.flowers.get(name) else {
            return Some(0);
        };
        stacks
            .iter()
            .map(|reading| match reading {
                Reading::Absent => Some(0),
                Reading::Unreadable => None,
                Reading::Known(n) => Some(u64::from(*n)),
            })
            .sum()
    }

    pub fn totals(&self, required: &[(String, u64)]) -> Result<Vec<(&str, u64)>, String> {
        let mut problems = Vec::new();
        for (name, need) in required {
            match self.count(name) {
                None => problems.push(format!("{name}需 {need} 株，库存数量未读清")),
                Some(have) if have < *need => problems.push(format!(
                    "{name}需 {need} 株，识别到 {have} 株，缺 {} 株",
                    need - have
                )),
                Some(_) => (),
            }
        }
        if !problems.is_empty() {
            return Err(format!(
                "库存核对未通过，整阵未摆放。{}。",
                problems.join("；")
            ));
        }
        Ok(self
            .first_read
            .iter()
            .filter_map(|name| self.count(name).map(|n| (name.as_str(), n)))
            .collect())
    }
}
