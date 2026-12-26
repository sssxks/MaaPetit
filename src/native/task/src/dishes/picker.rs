//! Read the seven-column picker without blocking input on OCR.
//!
//! Both layouts show two rows. Wheel events advance a whole page. A touch
//! swipe has no fixed pitch, so one row stays visible and carries a marker.
//! Pages own just the new price crops. Reads must be drained on every exit.
use super::verify_prices;
use std::collections::BTreeSet;

const ROW: usize = 7;
const PAGE: usize = 2 * ROW;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paging {
    Whole,
    Overlap,
}

#[derive(Clone, Copy, Debug)]
pub struct ServingPage {
    pub offset: usize,
    pub remaining: usize,
    pub read: usize,
}

impl ServingPage {
    fn new(offset: usize, count: usize, paging: Paging) -> Self {
        let remaining = count - offset;
        let read = if paging == Paging::Overlap && remaining > PAGE {
            ROW
        } else {
            remaining.min(PAGE)
        };
        Self {
            offset,
            remaining,
            read,
        }
    }
    pub fn visible(self) -> usize {
        self.remaining.min(PAGE)
    }
    pub fn more(self) -> bool {
        self.read < self.remaining
    }
}

/// The adapter validates physical page motion and freezes new crops before
/// any edit. A reading can finish while the host scrolls or dismisses.
/// Adapters must cancel or join their outstanding reads on error.
pub trait ServingPicker {
    type Reading;
    type Error;
    fn queue(&mut self, page: ServingPage) -> Result<Self::Reading, Self::Error>;
    fn marks(&mut self, expected: &[bool], wanted: &[bool]) -> Result<(), Self::Error>;
    fn advance(&mut self, page: ServingPage) -> Result<(), Self::Error>;
    fn dismiss(&mut self) -> Result<(), Self::Error>;
    fn collect(&mut self, reading: Self::Reading) -> Result<Vec<u32>, Self::Error>;
    fn invalid(reason: &'static str) -> Self::Error;
}

/// No confirm action is exposed here. The caller may commit provisional
/// changes only once all price batches have been reconciled in order.
pub fn scan_servings<P: ServingPicker>(
    picker: &mut P,
    paging: Paging,
    count: usize,
    total: u64,
    keep: &BTreeSet<usize>,
    expected: Option<&[u32]>,
) -> Result<Vec<u32>, P::Error> {
    if !(1..=99).contains(&count)
        || keep.last().is_some_and(|&i| i >= count)
        || expected.is_some_and(|old| old.len() != count)
        || (!keep.is_empty() && expected.is_none())
    {
        return Err(P::invalid("逐份选择无效"));
    }
    let mut queue = Vec::new();
    let mut offset = 0;
    loop {
        let page = ServingPage::new(offset, count, paging);
        queue.push((page.read, picker.queue(page)?));
        if paging == Paging::Overlap || !keep.is_empty() {
            let len = page.visible();
            let mut before = [true; PAGE];
            let mut after = [true; PAGE];
            if paging == Paging::Overlap {
                if offset != 0 {
                    before[ROW - 1] = false;
                }
                if page.more() {
                    after[PAGE - 1] = false;
                }
            }
            for (i, mark) in after.iter_mut().enumerate().take(page.read) {
                *mark = !keep.contains(&(offset + i));
            }
            // Cancel discards every provisional change. A scan never
            // needs to restore a marker that has already served its
            // purpose. Selections that confirm a subset must restore it.
            if paging == Paging::Overlap && offset != 0 && keep.is_empty() {
                after[ROW - 1] = false;
            }
            picker.marks(&before[..len], &after[..len])?;
        }
        if !page.more() {
            // Read-only pickers are safe to cancel with OCR still in flight.
            if keep.is_empty() {
                picker.dismiss()?;
            }
            break;
        }
        picker.advance(page)?;
        offset += page.read;
    }
    let mut out = Vec::with_capacity(count);
    for (n, pending) in queue {
        let values = picker.collect(pending)?;
        if values.len() != n {
            return Err(P::invalid("逐份数量或总价不符"));
        }
        out.extend(values);
    }
    verify_prices(&out, count, total, expected).map_err(P::invalid)?;
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Recording {
        read: Vec<(usize, usize)>,
        marks: Vec<(Vec<usize>, Vec<usize>)>,
        actions: Vec<&'static str>,
        corrupt: bool,
    }
    impl ServingPicker for Recording {
        type Error = &'static str;
        type Reading = ServingPage;
        fn queue(&mut self, p: ServingPage) -> Result<ServingPage, Self::Error> {
            self.read.push((p.offset, p.read));
            self.actions.push("queue");
            Ok(p)
        }
        fn marks(&mut self, before: &[bool], after: &[bool]) -> Result<(), Self::Error> {
            let off = |s: &[bool]| {
                s.iter()
                    .enumerate()
                    .filter_map(|(i, &v)| (!v).then_some(i))
                    .collect()
            };
            self.marks.push((off(before), off(after)));
            Ok(())
        }
        fn advance(&mut self, _: ServingPage) -> Result<(), Self::Error> {
            self.actions.push("next");
            Ok(())
        }
        fn dismiss(&mut self) -> Result<(), Self::Error> {
            self.actions.push("close");
            Ok(())
        }
        fn collect(&mut self, p: ServingPage) -> Result<Vec<u32>, Self::Error> {
            self.actions.push("collect");
            let mut v: Vec<u32> = (p.offset..p.offset + p.read)
                .map(|i| i as u32 + 1)
                .collect();
            if self.corrupt {
                v.reverse()
            }
            Ok(v)
        }
        fn invalid(reason: &'static str) -> Self::Error {
            reason
        }
    }

    #[test]
    fn every_size_reconciles_only_after_read_only_close() {
        for count in 1..=99 {
            let expected: Vec<u32> = (1..=count as u32).collect();
            let total = expected.iter().copied().map(u64::from).sum();
            for paging in [Paging::Whole, Paging::Overlap] {
                let mut picker = Recording::default();
                let out = scan_servings(&mut picker, paging, count, total, &BTreeSet::new(), None)
                    .unwrap();
                assert_eq!(out, expected);
                let n = picker.read.len();
                assert_eq!(picker.actions[2 * n - 1], "close");
                assert!(picker.actions[2 * n..].iter().all(|&s| s == "collect"));
            }
        }
    }

    #[test]
    fn touched_overlap_is_restored_unless_the_plan_keeps_that_serving() {
        let old: Vec<u32> = (1..=27).collect();
        let mut picker = Recording::default();
        scan_servings(
            &mut picker,
            Paging::Overlap,
            27,
            378,
            &BTreeSet::from([0, 11, 20, 24]),
            Some(&old),
        )
        .unwrap();
        assert_eq!(picker.read, [(0, 7), (7, 7), (14, 13)]);
        assert_eq!(
            picker.marks,
            [
                (vec![], vec![0, 13]),
                (vec![6], vec![4, 13]),
                (vec![6], vec![6, 10])
            ]
        );
        assert!(!picker.actions.contains(&"close"));
    }

    #[test]
    fn read_only_markers_are_discarded_by_cancel() {
        let mut picker = Recording::default();
        scan_servings(
            &mut picker,
            Paging::Overlap,
            27,
            378,
            &BTreeSet::new(),
            None,
        )
        .unwrap();
        assert_eq!(
            picker.marks,
            [
                (vec![], vec![13]),
                (vec![6], vec![6, 13]),
                (vec![6], vec![6])
            ]
        );
        assert_eq!(picker.actions.iter().filter(|&&x| x == "close").count(), 1);
    }

    #[test]
    fn a_late_reordered_page_rejects_the_entire_selection() {
        for paging in [Paging::Whole, Paging::Overlap] {
            let mut picker = Recording {
                corrupt: true,
                ..Default::default()
            };
            let old: Vec<u32> = (1..=27).collect();
            assert_eq!(
                scan_servings(
                    &mut picker,
                    paging,
                    27,
                    378,
                    &BTreeSet::from([13]),
                    Some(&old)
                ),
                Err("单价已变化")
            );
            assert!(!picker.actions.contains(&"close"));
        }
    }
}
