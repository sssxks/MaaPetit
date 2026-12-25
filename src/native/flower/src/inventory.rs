use std::collections::HashMap;

// A missing card is different from a visible card with an unreadable count.
#[derive(Default)]
enum Reading {
    #[default]
    Absent,
    Unreadable,
    Known(u32),
}

#[derive(Default)]
pub struct Inventory<'a> {
    required: Option<&'a [(String, u64)]>,
    flowers: HashMap<String, [Reading; 2]>,
    first_read: Vec<String>,
}

impl<'a> Inventory<'a> {
    pub fn new(required: Option<&'a [(String, u64)]>) -> Self {
        Self {
            required,
            ..Self::default()
        }
    }
    pub fn observe(&mut self, name: String, bud: bool, count: Option<u32>) -> Result<(), String> {
        if let Some(required) = self.required
            && !required.iter().any(|(key, _)| key == &name)
        {
            return Ok(());
        }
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

    pub fn totals(&self) -> Result<Vec<(&str, u64)>, String> {
        let mut problems = Vec::new();
        for (name, need) in self.required.unwrap_or_default() {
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

/// Index into the live page. Prefer the earliest pending color, then the first
/// readable stack on this page. Never use a position remembered from an old page.
pub fn select<'a>(
    wanted: impl IntoIterator<Item = &'a str>,
    page: &[(String, Option<u32>)],
) -> Option<usize> {
    wanted.into_iter().find_map(|name| {
        page.iter()
            .position(|(color, count)| color == name && count.is_some_and(|n| n > 0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_uses_target_order_then_card_order_and_ignores_unreadable_stacks() {
        let page = [
            ("B".into(), Some(4)),
            ("A".into(), None),
            ("A".into(), Some(2)),
            ("A".into(), Some(9)),
        ];
        assert_eq!(select(["A", "B"], &page), Some(2));
        assert_eq!(select(["A", "B"], &page[..2]), Some(0));
        assert_eq!(select(["C"], &page), None);
    }

    #[test]
    fn required_inventory_ignores_conflicts_on_unrelated_cards() {
        let required = [("A".into(), 4)];
        let mut inventory = Inventory::new(Some(&required));
        for (name, bud, count) in [
            ("B", true, 1),
            ("A", true, 2),
            ("B", true, 2),
            ("A", true, 2),
            ("A", false, 2),
        ] {
            inventory.observe(name.into(), bud, Some(count)).unwrap();
        }
        assert_eq!(inventory.totals().unwrap(), [("A", 4)]);
    }
}
