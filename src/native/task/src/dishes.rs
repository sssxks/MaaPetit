//! Which physical stacks must be visited to verify a serving plan.
//! The same price can occur at several positions in the picker.
mod prices;
pub use prices::{PriceQueue, PriceRead, with_price_queue};
mod inventory;
pub use inventory::{DishInventory, DishScan, read_while_releasing, scan_inventory};
mod picker;
pub use picker::{Paging, ServingPage, ServingPicker, scan_servings};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub struct DishStock {
    pub slot: usize,
    pub stamina: u32,
    pub count: usize,
}

impl DishStock {
    fn strength(&self, count: usize) -> u64 {
        u64::from(self.stamina) * count as u64
    }
}

/// Return the *retained* indices of each stack that needs verification.
/// A full set is a reserve witness. The caller must leave it unselected.
pub fn dish_checks(
    stacks: impl IntoIterator<Item = DishStock>,
    sell: &BTreeMap<String, Vec<usize>>,
    reserve: u64,
) -> Result<BTreeMap<usize, BTreeSet<usize>>, &'static str> {
    if sell.is_empty() {
        return Err("请先选择待售料理");
    }
    let mut seen = BTreeSet::new();
    let mut checks = BTreeMap::new();
    let mut retained = Vec::new();
    let mut missing = reserve;
    for dish in stacks {
        if !seen.insert(dish.slot) || dish.stamina == 0 || !(1..=99).contains(&dish.count) {
            return Err("料理扫描记录无效");
        }
        let Some(indices) = sell.get(&dish.slot.to_string()) else {
            retained.push(dish);
            continue;
        };
        let mut keep: BTreeSet<_> = (0..dish.count).collect();
        if indices.is_empty() || !indices.iter().all(|i| keep.remove(i)) {
            return Err("逐份选择无效");
        }
        missing = missing.saturating_sub(dish.strength(keep.len()));
        checks.insert(dish.slot, keep);
    }
    if checks.len() != sell.len() {
        return Err("方案与扫描记录不符");
    }
    // Partial stacks already count. Prefer the largest remaining
    // contributions to minimize how many extra stacks need inspection.
    if missing != 0 {
        retained.sort_by_key(|dish| std::cmp::Reverse(dish.strength(dish.count)));
        for dish in retained {
            checks.insert(dish.slot, (0..dish.count).collect());
            missing = missing.saturating_sub(dish.strength(dish.count));
            if missing == 0 {
                break;
            }
        }
    }
    if missing != 0 {
        return Err("力气储备不足");
    }
    Ok(checks)
}

/// Comparing totals alone would accept a swapped price pair and sell the
/// wrong serving. Compare the physical order before confirming the picker.
pub fn verify_prices(
    prices: &[u32],
    count: usize,
    total: u64,
    expected: Option<&[u32]>,
) -> Result<(), &'static str> {
    if !(1..=99).contains(&count)
        || prices.len() != count
        || prices.contains(&0)
        || prices.iter().copied().map(u64::from).sum::<u64>() != total
    {
        return Err("逐份数量或总价不符");
    }
    if expected.is_some_and(|old| prices != old) {
        return Err("单价已变化");
    }
    Ok(())
}

/// The quantity slider and detail panel must both reflect this subtotal.
pub fn dish_amount(prices: &[u32], keep: &BTreeSet<usize>) -> (usize, u64) {
    prices
        .iter()
        .enumerate()
        .filter(|(i, _)| !keep.contains(i))
        .fold((0, 0), |(n, sum), (_, &price)| {
            (n + 1, sum + u64::from(price))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(slot: usize, stamina: u32, count: usize) -> DishStock {
        DishStock {
            slot,
            stamina,
            count,
        }
    }

    #[test]
    fn partial_stack_counts_toward_reserve_and_larger_witness_is_preferred() {
        let stock = [stack(0, 70, 2), stack(4, 30, 1), stack(8, 50, 3)];
        let sell = BTreeMap::from([("0".into(), vec![1])]);
        let checks = dish_checks(stock, &sell, 220).unwrap();
        assert_eq!(
            checks,
            BTreeMap::from([(0, BTreeSet::from([0])), (8, BTreeSet::from([0, 1, 2]))])
        );
        assert!(dish_checks(stock, &sell, 251).is_err());
    }

    #[test]
    fn price_order_matters_across_page_boundaries() {
        let mut prices = vec![32; 14];
        prices.push(30);
        let mut reordered = prices.clone();
        reordered.swap(13, 14);
        let total = 14 * 32 + 30;
        assert!(verify_prices(&prices, 15, total, Some(&prices)).is_ok());
        assert!(verify_prices(&reordered, 15, total, Some(&prices)).is_err());
        assert_eq!(dish_amount(&prices, &BTreeSet::from([14])), (14, 448));
    }

    #[test]
    fn physical_positions_cannot_be_repeated_or_aliased() {
        for (slot, indices) in [
            ("1", vec![0, 0]),
            ("1", vec![2]),
            ("01", vec![0]),
            ("0", vec![0]),
        ] {
            let sell = BTreeMap::from([(slot.into(), indices)]);
            assert!(dish_checks([stack(1, 70, 2)], &sell, 0).is_err());
        }
    }
}
