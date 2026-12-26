use super::{
    super::color_template::Template,
    detail::Screen,
    grid::{self, Slot},
    plan::{Plan, Selection},
};

pub(super) type Result<T = ()> = std::result::Result<T, &'static str>;

/// Only these controls are actionable. The sale button is an OCR anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Control {
    Creatures,
    Inspect(Slot),
    Cancel(Slot),
    Decrease,
    Increase,
    Minimum,
    Scroll,
}
pub(super) trait Ui {
    type Frame<'a>: Screen
    where
        Self: 'a;
    fn capture(&self) -> Result<Self::Frame<'_>>;
    fn perform(&self, control: Control) -> Result;
    fn log(&self, text: &str);
    fn inventory(&self) -> Result<Self::Frame<'_>> {
        let screen = self.capture()?;
        if !screen.shop() || !screen.creatures() {
            return Err("未确认格连商店出售页的生物标签，已停止。");
        }
        Ok(screen)
    }
}

fn cancel(ui: &impl Ui, slot: Slot) -> Result {
    for _ in 0..3 {
        ui.perform(Control::Cancel(slot))?;
        if !slot.selected(ui.inventory()?.pixels()) {
            return Ok(());
        }
    }
    Err("无法确认撤销勾选，已停止。请手动取消多余勾选。")
}

fn adjust(ui: &impl Ui, slot: Slot, selection: &Selection) -> Result<bool> {
    let mut qty = selection.stock;
    // Always read back the affected slot. A delayed or missed click must
    // never advance the ledger or turn a decrement into a second selection.
    for n in 0..=176 {
        if qty == selection.qty {
            return Ok(true);
        }
        let control = if n == 0 && qty - selection.qty > 10 && selection.qty < qty / 2 {
            Control::Minimum
        } else if qty > selection.qty {
            Control::Decrease
        } else {
            Control::Increase
        };
        ui.perform(control)?;
        let screen = ui.inventory()?;
        let pixels = screen.pixels();
        if !slot.selected(pixels) {
            return Err("调整数量时勾选状态发生变化。");
        }
        if !grid::bubble(pixels) {
            return Ok(false);
        }
        let Some(next) = screen.counter(slot) else {
            return Ok(false);
        };
        if next > selection.stock || next == 0 || next == qty {
            return Ok(false);
        }
        qty = next;
    }
    Ok(false)
}

#[derive(Default)]
struct Tail {
    // None until the first aquatic item. Unknown or skipped tiles do not
    // indicate that we have entered the non-aquatic part of the list.
    non_aquatic: Option<u8>,
}
impl Tail {
    fn observe(&mut self, aquatic: bool) {
        if aquatic {
            self.non_aquatic = Some(0);
        } else if let Some(count) = &mut self.non_aquatic {
            *count += 1;
        }
    }
    fn finished(&self) -> bool {
        self.non_aquatic.is_some_and(|count| count >= 12)
    }
}

fn inspect(
    ui: &impl Ui,
    slot: Slot,
    stock: Option<u32>,
    plan: &mut Plan,
    tail: &mut Tail,
) -> Result {
    ui.perform(Control::Inspect(slot))?;
    let screen = ui.inventory()?;
    if !slot.selected(screen.pixels()) {
        return Err("未确认目标格已勾选，已停止。");
    }
    let Some(detail) = screen.detail(slot) else {
        return cancel(ui, slot);
    };
    if !detail.category.is_empty() {
        tail.observe(detail.aquatic());
    }
    let Some(draft) = plan.draft(&detail, stock) else {
        return cancel(ui, slot);
    };
    if !adjust(ui, slot, &draft)? {
        ui.log("调数复核失败，撤销本格勾选。");
        return cancel(ui, slot);
    }
    ui.log(&format!(
        "已勾选 {}（{}★）{} / {} 条。",
        draft.species, draft.stars, draft.qty, draft.stock
    ));
    plan.commit(draft);
    Ok(())
}

pub(super) fn select(ui: &impl Ui, warning: &Template, plan: &mut Plan) -> Result {
    let first = ui.capture()?;
    if !first.shop() {
        return Err("请先打开格连商店出售页。");
    }
    if !plan.pending() {
        return Ok(());
    }
    if !first.creatures() {
        ui.perform(Control::Creatures)?;
    }
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut preselected = false;
    let mut tail = Tail::default();
    for page in 0..25 {
        let start = ui.inventory()?;
        let rows = grid::rows(start.pixels());
        if rows.is_empty() || rows.iter().any(|r| r.len() > 4) {
            return Err("没有识别到可靠的四列背包布局。");
        }
        for row in rows {
            let signature = |pixels: &super::Pixels| {
                row.iter()
                    .flat_map(|s| grid::fingerprint(pixels, [s.x - 18, s.y - 18, 36, 36]))
                    .collect::<Vec<_>>()
            };
            let original = signature(start.pixels());
            if seen.iter().any(|old| grid::similar(old, &original, 5.5)) {
                continue;
            }
            seen.push(original);
            let prior = plan.slots;
            for &slot in &row {
                if !plan.pending() {
                    return Ok(());
                }
                if slot.selected(start.pixels()) {
                    if !preselected {
                        ui.log("保留已有勾选，其数量未从今日配额扣除，请手动核对。");
                        preselected = true;
                    }
                    continue;
                }
                if plan.config.exclude_undonated && slot.warning(start.pixels(), warning) {
                    continue;
                }
                let stock = start.stock(slot);
                if stock.is_some_and(|n| n <= plan.config.reserve()) {
                    continue;
                }
                // Refresh before tapping a tile. A user's scroll or tab change
                // invalidates the old coordinates even while the shop is open.
                let fresh = ui.inventory()?;
                let icon = [slot.x - 18, slot.y - 18, 36, 36];
                if slot.selected(fresh.pixels())
                    || !grid::similar(
                        &grid::fingerprint(fresh.pixels(), icon),
                        &grid::fingerprint(start.pixels(), icon),
                        5.5,
                    )
                {
                    return Err("背包内容发生变化，已停止勾选。");
                }
                inspect(ui, slot, stock, plan, &mut tail)?;
                if tail.finished() {
                    ui.log("连续识别到 12 格非水生生物，结束扫描。");
                    return Ok(());
                }
            }
            if prior != plan.slots && plan.pending() {
                seen.push(signature(ui.inventory()?.pixels()));
            }
        }
        if page == 24 || !plan.pending() {
            break;
        }
        let region = [880, 35, 315, 610];
        let before = grid::fingerprint(ui.inventory()?.pixels(), region);
        let mut moved = false;
        for _ in 0..2 {
            ui.perform(Control::Scroll)?;
            let after = grid::fingerprint(ui.inventory()?.pixels(), region);
            if !grid::similar(&before, &after, 3.5) {
                moved = true;
                break;
            }
        }
        if !moved {
            break;
        }
    }
    Ok(())
}

#[test]
fn non_aquatic_tail_starts_only_after_fish() {
    let mut tail = Tail::default();
    for _ in 0..15 {
        tail.observe(false);
    }
    assert!(!tail.finished());
    for _ in 0..2 {
        tail.observe(true);
        for _ in 0..11 {
            tail.observe(false);
        }
        assert!(!tail.finished());
    }
    tail.observe(false);
    assert!(tail.finished());
}
