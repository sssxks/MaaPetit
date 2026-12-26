//! Inventory order, progress and error recovery for both shop layouts.
//! Adapters prove page overlap before yielding the next physical position.
use std::collections::BTreeSet;

/// Decode the frozen detail frame while the input thread removes the old
/// checkmark. Keep ownership for recovery until the adapter verifies removal.
pub fn read_while_releasing<S, T: Send, E: From<&'static str>>(
    previous: &mut Option<S>,
    read: impl FnOnce() -> T + Send,
    release: impl FnOnce(&S) -> Result<(), E>,
) -> Result<T, E> {
    let Some(slot) = previous.as_ref() else {
        return Ok(read());
    };
    let (removed, result) = std::thread::scope(|scope| {
        let job = scope.spawn(read);
        let removed = release(slot);
        let result = job.join();
        (removed, result)
    });
    removed?;
    *previous = None;
    result.map_err(|_| E::from("读取料理详情已中断"))
}

pub trait DishInventory {
    type Slot;
    type Dish;
    type Error;

    fn next_slot(&mut self) -> Result<Option<(usize, Self::Slot)>, Self::Error>;
    fn progress(&mut self, slot: usize, verified: usize) -> Result<(), Self::Error>;
    fn inspect(
        &mut self,
        index: usize,
        slot: &Self::Slot,
    ) -> Result<Option<Self::Dish>, Self::Error>;

    /// A retry is safe only when the game is still in the shop, the
    /// picker is closed and our temporary checkmarks have been removed.
    fn recover(&mut self, slot: &Self::Slot, error: &Self::Error) -> Result<bool, Self::Error>;
    fn invalid(message: &'static str) -> Self::Error;
}

pub struct DishScan<D> {
    pub dishes: Vec<D>,
    pub skipped: usize,
}

/// None visits all stacks for pricing. A selection must account for every
/// requested slot, including the fully retained reserve witnesses.
pub fn scan_inventory<V: DishInventory>(
    view: &mut V,
    mut targets: Option<BTreeSet<usize>>,
) -> Result<DishScan<V::Dish>, V::Error> {
    let mut result = DishScan {
        dishes: vec![],
        skipped: 0,
    };
    let mut previous = None;
    while targets.as_ref().is_none_or(|set| !set.is_empty()) {
        let Some((index, slot)) = view.next_slot()? else {
            if targets.is_some() {
                return Err(V::invalid("未找到全部待核对料理"));
            }
            break;
        };
        if previous.is_some_and(|prev| prev >= index) {
            return Err(V::invalid("背包位置重复，请重新扫描"));
        }
        previous = Some(index);
        if let Some(required) = &mut targets
            && !required.remove(&index)
        {
            continue;
        }
        view.progress(index + 1, result.dishes.len())?;
        let mut retried = false;
        loop {
            match view.inspect(index, &slot) {
                Ok(Some(dish)) => {
                    result.dishes.push(dish);
                    break;
                }
                Ok(None) if targets.is_none() => {
                    result.skipped += 1;
                    break;
                }
                Ok(None) => return Err(V::invalid("料理已变化，请重新扫描")),
                Err(error) => {
                    // Partial selection is not idempotent. Never continue on
                    // a changed stack or repeat a modifying operation.
                    if targets.is_some() || !view.recover(&slot, &error)? || retried {
                        return Err(error);
                    }
                    retried = true;
                }
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_failure_preserves_the_slot_for_recovery() {
        let mut previous = Some(7);
        let result = read_while_releasing(&mut previous, || 42, |_| Err("still checked"));
        assert_eq!(result, Err("still checked"));
        assert_eq!(previous, Some(7));
        let (tx, rx) = std::sync::mpsc::channel();
        let result = read_while_releasing(
            &mut previous,
            move || rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(),
            |&s| {
                tx.send(s).unwrap();
                Ok::<_, &str>(())
            },
        );
        assert_eq!(result, Ok(7));
        assert_eq!(previous, None);
    }

    use std::collections::VecDeque;

    #[derive(Default)]
    struct Reader {
        grid: VecDeque<usize>,
        outcomes: VecDeque<Result<Option<usize>, &'static str>>,
        visits: Vec<usize>,
        progress: Vec<(usize, usize)>,
        cleanups: usize,
        blocked: bool,
    }
    impl DishInventory for Reader {
        type Slot = ();
        type Dish = usize;
        type Error = &'static str;

        fn next_slot(&mut self) -> Result<Option<(usize, ())>, Self::Error> {
            Ok(self.grid.pop_front().map(|i| (i, ())))
        }
        fn progress(&mut self, i: usize, n: usize) -> Result<(), Self::Error> {
            self.progress.push((i, n));
            Ok(())
        }
        fn inspect(&mut self, i: usize, _: &()) -> Result<Option<usize>, Self::Error> {
            self.visits.push(i);
            self.outcomes.pop_front().unwrap_or(Ok(Some(i)))
        }
        fn recover(&mut self, _: &(), _: &&'static str) -> Result<bool, Self::Error> {
            self.cleanups += 1;
            Ok(!self.blocked)
        }
        fn invalid(msg: &'static str) -> Self::Error {
            msg
        }
    }
    #[test]
    fn retry_does_not_double_count_the_stack_or_advance_progress() {
        let mut r = Reader {
            grid: [0, 1, 2].into(),
            outcomes: [Err("OCR"), Ok(Some(0)), Ok(None)].into(),
            ..Default::default()
        };
        let result = scan_inventory(&mut r, None).unwrap();
        assert_eq!(r.visits, [0, 0, 1, 2]);
        assert_eq!(r.progress, [(1, 0), (2, 1), (3, 1)]);
        assert_eq!(r.cleanups, 1);
        assert_eq!((result.dishes, result.skipped), (vec![0, 2], 1));
    }
    #[test]
    fn block_or_exhausted_retry_never_returns_an_incomplete_inventory() {
        for blocked in [true, false] {
            let mut r = Reader {
                grid: [0, 1].into(),
                outcomes: [Err("bad"), Err("bad")].into(),
                blocked,
                ..Default::default()
            };
            assert!(scan_inventory(&mut r, None).is_err());
            assert_eq!(r.visits.len(), if blocked { 1 } else { 2 });
            assert_eq!(r.cleanups, r.visits.len());
        }
        let mut stale = Reader {
            grid: [0, 1, 1].into(),
            ..Default::default()
        };
        assert!(scan_inventory(&mut stale, None).is_err());
    }
    #[test]
    fn preselection_stops_at_the_final_target_and_never_retries() {
        let mut r = Reader {
            grid: [0, 1, 2, 3].into(),
            ..Default::default()
        };
        scan_inventory(&mut r, Some([1, 2].into())).unwrap();
        assert_eq!(r.visits, [1, 2]);
        assert_eq!(r.grid, [3]);
        for outcome in [Err("price"), Ok(None), Ok(Some(3))] {
            let mut r = Reader {
                grid: [0, 3].into(),
                outcomes: [outcome].into(),
                ..Default::default()
            };
            assert!(scan_inventory(&mut r, Some([3, 4].into())).is_err());
            assert_eq!(r.visits, [3]);
            assert_eq!(r.cleanups, 0);
        }
    }
}
