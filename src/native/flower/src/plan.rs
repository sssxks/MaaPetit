use crate::{INVALID_LAYOUT, Target};
use std::collections::{HashMap, HashSet};

pub const INVALID_RESERVE: &str = "预留母株数量无效。";
pub const INVALID_CONFIRMED: &str = "上次摆放进度与花田不符。";
pub const INVALID_PENDING: &str = "待核对格无效。";

impl Target {
    pub fn index(&self, cols: usize) -> Result<usize, &'static str> {
        if self.col >= cols {
            return Err(INVALID_LAYOUT);
        }
        self.row
            .checked_mul(cols)
            .and_then(|start| start.checked_add(self.col))
            .ok_or(INVALID_LAYOUT)
    }

    pub fn label(&self) -> String {
        format!(
            "第 {} 行第 {} 列",
            self.row.saturating_add(1),
            self.col.saturating_add(1)
        )
    }
}

/// Only remaining colors consume reserve. Preserve first-use order in shortage reports.
pub fn requirements<'a>(
    targets: impl IntoIterator<Item = &'a Target>,
    reserve: &HashMap<String, u8>,
) -> Result<Vec<(&'a str, u64)>, &'static str> {
    if reserve.values().any(|&n| n > 99) {
        return Err(INVALID_RESERVE);
    }
    let mut order = Vec::new();
    let mut counts = HashMap::new();
    for target in targets {
        let name = target.name.as_str();
        let count = counts.entry(name).or_insert_with(|| {
            order.push(name);
            u64::from(reserve.get(name).copied().unwrap_or_default())
        });
        *count += 1;
    }
    Ok(order.into_iter().map(|name| (name, counts[name])).collect())
}

pub enum Checkpoint {
    Missing,
    OtherLayout {
        unfinished: bool,
    },
    Current {
        confirmed: Vec<usize>,
        pending: Option<usize>,
    },
}

pub struct Resume {
    pub confirmed: Vec<usize>,
    /// Positions in the original target list, not flattened map coordinates.
    pub remaining: Vec<usize>,
}

pub fn recover<'a>(
    targets: impl IntoIterator<Item = &'a Target>,
    cols: usize,
    checkpoint: Checkpoint,
    resume: bool,
) -> Result<Resume, String> {
    let (mut confirmed, pending) = match checkpoint {
        Checkpoint::Missing if resume => return Err("未找到上次摆放进度，无法恢复。".into()),
        Checkpoint::OtherLayout { .. } if resume => {
            return Err("阵型与上次记录不符，无法恢复。请重新载入原阵型。".into());
        }
        Checkpoint::OtherLayout { unfinished: true } => {
            return Err("上次阵型尚未完成，请核对现场并载入原阵型，或清场后重摆。".into());
        }
        Checkpoint::Current { confirmed, pending } => (confirmed, pending),
        _ => (vec![], None),
    };
    let targets = targets
        .into_iter()
        .map(|t| Ok((t.index(cols)?, t)))
        .collect::<Result<Vec<_>, &'static str>>()?;
    let valid: HashSet<_> = targets.iter().map(|&(i, _)| i).collect();
    if !confirmed.iter().all(|i| valid.contains(i)) {
        return Err(INVALID_CONFIRMED.into());
    }
    // A pending write precedes the physical drop. Replaying it could duplicate a plant.
    if let Some(index) = pending {
        let (_, target) = targets
            .iter()
            .find(|(i, _)| *i == index)
            .ok_or(INVALID_PENDING)?;
        return Err(format!(
            "{}{}落位结果未知，请人工核对该格，清空目标区域后再重新开始。",
            target.label(),
            target.name
        ));
    }
    match (confirmed.is_empty(), resume) {
        (true, true) => return Err("没有需要恢复的摆放进度。".into()),
        (false, false) => {
            return Err(format!(
                "上次已确认 {} 株，请核对地图后选择恢复或重新开始。",
                confirmed.len()
            ));
        }
        _ => (),
    }
    confirmed.sort_unstable();
    confirmed.dedup();
    let remaining: Vec<_> = targets
        .iter()
        .enumerate()
        .filter_map(|(pos, (index, _))| confirmed.binary_search(index).is_err().then_some(pos))
        .collect();
    if remaining.is_empty() {
        return Err("上次已确认全部落位。".into());
    }
    Ok(Resume {
        confirmed,
        remaining,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn targets() -> [Target; 3] {
        [
            Target {
                name: "A".into(),
                col: 1,
                row: 0,
            },
            Target {
                name: "B".into(),
                col: 0,
                row: 1,
            },
            Target {
                name: "A".into(),
                col: 2,
                row: 1,
            },
        ]
    }

    #[test]
    fn resume_keeps_sparse_coordinates_and_reserves_once_per_remaining_color() {
        let targets = targets();
        let saved = Checkpoint::Current {
            confirmed: vec![3, 3],
            pending: None,
        };
        let plan = recover(&targets, 3, saved, true).unwrap();
        assert_eq!(plan.confirmed, [3]);
        let reserve = HashMap::from([("B".into(), 5), ("A".into(), 2)]);
        let required = requirements(plan.remaining.iter().map(|&i| &targets[i]), &reserve).unwrap();
        assert_eq!(required, [("A", 4)]);
    }

    #[test]
    fn uncertain_drop_blocks_both_fresh_and_resumed_runs() {
        for resume in [true, false] {
            let saved = Checkpoint::Current {
                confirmed: vec![3],
                pending: Some(5),
            };
            let error = recover(&targets(), 3, saved, resume).err().unwrap();
            assert!(error.starts_with("第 2 行第 3 列A落位结果未知"));
        }
    }
}
