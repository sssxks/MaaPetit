use super::*;
use petit_task::DishInventory;

impl View<'_> {
    pub(super) fn empty(&self) -> bool {
        self.text([635, 600, 220, 100]).is_some_and(|s| {
            let label = detail::compact(&s);
            !label.contains(|c: char| c.is_ascii_digit())
                && (label.contains("选择出售物品") || label.contains("selectitems"))
        })
    }
    fn menu(&self) -> bool {
        patch(self.pixels(), [853, 364, 180, 279])
            .filter(|p| p[1] < 100)
            .count()
            > 25110
    }
    fn consumables(&self) -> bool {
        patch(self.pixels(), [1196, 193, 48, 44])
            .filter(|p| p[1] < 100)
            .count()
            > 739
    }
}

struct Page {
    slots: Vec<Slot>,
    icons: Vec<Vec<u8>>,
    areas: Vec<Vec<u8>>,
    image: Vec<u8>,
}
fn icon(p: &Pixels, s: Slot) -> Vec<u8> {
    patch(p, [s.x - 16, s.y - 16, 32, 32]).flatten().collect()
}
impl Page {
    fn read(frame: &View<'_>) -> Result<Self> {
        let pixels = frame.pixels();
        let mut rows = grid::rows(pixels);
        rows.retain(|r| r.iter().all(|s| (78..=610).contains(&s.y)));
        if rows.len() > 1 && rows[0].len() < 4 && rows[0][0].y < 100 {
            rows.remove(0);
        }
        if rows.is_empty()
            || rows
                .iter()
                .enumerate()
                .any(|(i, r)| r.len() > 4 || i + 1 < rows.len() && r.len() != 4)
        {
            return Err("未识别到完整的四列背包");
        }
        let slots: Vec<_> = rows.into_iter().flatten().collect();
        let icons = slots.iter().map(|&s| icon(pixels, s)).collect();
        let areas = slots
            .iter()
            .map(|s| {
                patch(pixels, [s.x - 28, s.y - 28, 56, 56])
                    .flatten()
                    .collect()
            })
            .collect();
        Ok(Self {
            areas,
            slots,
            icons,
            image: grid::fingerprint(pixels, [884, 55, 292, 570]),
        })
    }
    fn overlap(&self, next: &Self) -> Result<usize> {
        let mut candidates = Vec::new();
        for i in (0..self.slots.len()).step_by(4) {
            let n = self.slots.len() - i;
            if n > next.slots.len() || (!n.is_multiple_of(4) && n != next.slots.len()) {
                continue;
            }
            let mut shifts = Vec::new();
            let mut errors = Vec::new();
            for start in (0..n).step_by(4) {
                let mut deltas = Vec::new();
                let mut error = 0.;
                for j in start..(start + 4).min(n) {
                    let dy = self.slots[i + j].y as f32 - next.slots[j].y as f32;
                    let (score, offset) = match_icon(&self.icons[i + j], &next.areas[j]);
                    deltas.push(dy - offset);
                    error += score;
                }
                errors.push(error / deltas.len() as f32);
                shifts.push(median(&mut deltas));
                if errors.last().is_some_and(|&e| e >= 30.) {
                    break;
                }
            }
            if errors.iter().any(|&e| e >= 30.) {
                continue;
            }
            let shift = median(&mut shifts);
            if shift > 0. && shift <= 356. && shifts.iter().all(|v| (v - shift).abs() <= 6.) {
                candidates.push((errors.iter().sum::<f32>() / errors.len() as f32, n));
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        let &(score, n) = candidates.first().ok_or("背包翻页无法对齐")?;
        if candidates
            .get(1)
            .is_some_and(|(next, _)| next - score <= 1.)
        {
            return Err("翻页位置不唯一");
        }
        Ok(n)
    }
}

fn median(values: &mut [f32]) -> f32 {
    values.sort_by(f32::total_cmp);
    (values[(values.len() - 1) / 2] + values[values.len() / 2]) * 0.5
}

// glenn_food.match_icon: search ±12 px within one curved grid tile.
// Compare all BGR channels and correct the vertical center for raised badges.
fn match_icon(icon: &[u8], area: &[u8]) -> (f32, f32) {
    let mut best = u32::MAX;
    let mut offset = 0.;
    for y in 0..=24 {
        for x in 0..=24 {
            let mut error = 0;
            for (i, line) in icon.as_chunks::<96>().0.iter().enumerate() {
                let start = ((i + y) * 56 + x) * 3;
                for (&a, &b) in line.iter().zip(&area[start..start + 96]) {
                    let d = a as i32 - b as i32;
                    error += (d * d) as u32;
                }
                if error >= best {
                    break;
                }
            }
            if error < best {
                best = error;
                offset = y as f32 - 12.;
            }
        }
    }
    if icon.iter().all(|v| *v == icon[0]) {
        offset = 0.;
    }
    ((best as f32 / icon.len() as f32).sqrt(), offset)
}

impl Shop<'_> {
    // glenn_food.scroll_grid: a pair of identical frames before any
    // movement is not proof that the list reached its edge.
    fn scroll_food(&self, initial: &[u8], ticks: i32) -> Result<(Page, bool)> {
        for _ in 0..2 {
            self.wheel(1035, 350, ticks)?;
            let mut previous = initial.to_vec();
            let mut moving = false;
            let mut bounced = false;
            let mut stable = 0;
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(1200) {
                self.session.foreground().ok_or(INTERRUPTED)?;
                let frame = self.capture()?;
                let current = grid::fingerprint(frame.pixels(), [884, 55, 292, 570]);
                moving |= !grid::similar(initial, &current, 3.);
                let band = if ticks > 0 {
                    [907, 68, 260, 69]
                } else {
                    [907, 548, 260, 67]
                };
                let (min, max) = patch(frame.pixels(), band)
                    .fold((255u8, 0u8), |(lo, hi), [_, g, _]| (lo.min(g), hi.max(g)));
                let blank = min > 190 && max - min < 5;
                bounced |= moving && blank;
                if moving && grid::similar(&previous, &current, 1.) {
                    stable += 1;
                    if stable >= 2 && frame.consumables() && !frame.menu() {
                        if let Ok(page) = Page::read(&frame) {
                            let first = page.slots[0].y;
                            if ticks < 0 || first <= 150 {
                                let edge = if ticks > 0 {
                                    first <= 115
                                } else {
                                    page.slots.last().unwrap().y >= 585
                                };
                                return Ok((page, bounced && edge && !blank));
                            }
                        }
                    }
                } else {
                    stable = 0
                }
                previous = current;
            }
            if moving {
                return Err("背包滚动未稳定");
            }
            let page = Page::read(&self.capture()?)?;
            if page.slots.last().unwrap().y < 540 && grid::similar(initial, &page.image, 3.) {
                return Ok((page, true));
            }
        }
        Err("未能确认背包滚动")
    }
    fn filter_food(&self) -> Result<Page> {
        if !self.capture()?.consumables() {
            self.click(1220, 215)?;
            self.until(|f| f.consumables(), "未进入消耗品")?;
        }
        if !self.capture()?.menu() {
            self.click(948, 680)?;
            self.until(|f| f.menu(), "未打开筛选菜单")?;
        }
        self.wheel(945, 520, -5)?;
        self.pause(360)?;
        let mut y = None;
        self.until(
            |f| {
                if !f.menu() {
                    return false;
                }
                y = f
                    .frame
                    .ocr([840, 510, 214, 90])
                    .unwrap_or_default()
                    .into_iter()
                    .find(|h| {
                        (530..=560).contains(&h.rect.y)
                            && matches!(
                                detail::compact(&h.text).as_str(),
                                "food" | "食物" | "食品" | "料理" | "美食"
                            )
                    })
                    .map(|h| h.rect.y + h.rect.height / 2);
                y.is_some()
            },
            "未找到食物筛选",
        )?;
        self.click(948, y.ok_or("筛选位置不明")? as usize)?;
        self.until(|f| !f.menu() && f.consumables(), "筛选未关闭")?;
        let mut old = grid::fingerprint(self.capture()?.pixels(), [884, 55, 292, 570]);
        for _ in 0..20 {
            let (next, top) = self.scroll_food(&old, 10)?;
            if top || grid::similar(&old, &next.image, 3.) {
                if !self.capture()?.empty() {
                    return Err("待售列表未清空");
                }
                return Ok(next);
            }
            old = next.image;
        }
        Err("背包未回到顶部")
    }
}
pub(super) struct Backpack<'a, 's> {
    shop: &'a Shop<'s>,
    request: &'a str,
    names: &'a RecipeNames,
    plan: Option<&'a BTreeMap<usize, Target>>,
    page: Page,
    pos: usize,
    index: usize,
    pages: usize,
    cursor: ScanCursor<'a>,
    picker_closed: bool,
    bottom: bool,
}
impl<'a, 's> Backpack<'a, 's> {
    fn wait_for_hover(&mut self, fresh: &View<'_>, slot: Slot) -> Result {
        if std::mem::take(&mut self.picker_closed) {
            // The modal disappears before inventory hit testing resumes.
            // Measure enlargement only after checking the unhovered icon.
            let region = [slot.x - 25, slot.y - 25, 50, 50];
            let before = grid::fingerprint(fresh.pixels(), region);
            self.shop.hover(slot.x as i32, slot.y as i32)?;
            let start = Instant::now();
            self.shop.until(
                |v| {
                    !v.picker()
                        && v.consumables()
                        && !v.menu()
                        && !v.marked(slot)
                        && (start.elapsed() >= Duration::from_millis(300)
                            || !grid::similar(&before, &grid::fingerprint(v.pixels(), region), 1.5))
                },
                "未返回背包",
            )?;
        }
        Ok(())
    }
    fn clear_previous(&mut self) -> Result {
        self.cursor.ready = None;
        if let Some(s) = self.cursor.previous {
            let frame = self.shop.capture()?;
            if !frame.shop() || frame.picker() || !frame.marked(s) {
                return Err("上一格勾选状态已变化");
            }
            self.shop.click(s.x + 15, s.y - 22)?;
            self.shop
                .until(|f| !f.picker() && !f.marked(s), "未能清空待售列表")?;
            self.cursor.previous = None;
        }
        Ok(())
    }
    pub(super) fn open(
        shop: &'a Shop<'s>,
        request: &'a str,
        names: &'a RecipeNames,
        plan: Option<&'a BTreeMap<usize, Target>>,
    ) -> Result<Self> {
        Ok(Self {
            shop,
            request,
            names,
            plan,
            page: shop.filter_food()?,
            pos: 0,
            index: 0,
            pages: 1,
            cursor: ScanCursor::default(),
            picker_closed: false,
            bottom: false,
        })
    }
}
impl DishInventory for Backpack<'_, '_> {
    type Slot = Slot;
    type Dish = Dish;
    type Error = &'static str;
    fn next_slot(&mut self) -> Result<Option<(usize, Slot)>> {
        while self.pos == self.page.slots.len() {
            if self.pages >= 30 {
                return Err("背包翻页次数超限");
            }
            let before = self.shop.capture()?;
            if self.picker_closed {
                let witness = self
                    .page
                    .slots
                    .iter()
                    .copied()
                    .find(|s| !before.marked(*s))
                    .ok_or("无法确认背包已恢复")?;
                self.wait_for_hover(&before, witness)?;
            }
            // glenn_food.grid: a full tile at y>=460 remains visible
            // after five ticks. Remap by verified overlap, never by delta.
            let carry = self.cursor.previous.filter(|s| !self.bottom && s.y >= 460);
            self.cursor.ready = None;
            if let Some(s) = carry {
                if !before.marked(s) {
                    return Err("翻页前勾选状态已变化");
                }
            } else {
                self.clear_previous()?;
                if self.plan.is_none() {
                    self.shop.until(|v| v.empty(), "翻页前待售列表未清空")?;
                }
            }
            if self.bottom {
                return Ok(None);
            }
            let snapshot = self.shop.capture()?;
            let initial = grid::fingerprint(snapshot.pixels(), [884, 55, 292, 570]);
            self.page.icons = self
                .page
                .slots
                .iter()
                .map(|&s| icon(snapshot.pixels(), s))
                .collect();
            let (next, bottom) = self.shop.scroll_food(&initial, -5)?;
            if grid::similar(&initial, &next.image, 3.) {
                self.clear_previous()?;
                if self.plan.is_none() {
                    self.shop.until(|v| v.empty(), "待售列表未清空")?;
                }
                return Ok(None);
            }
            self.bottom = bottom;
            let mut page = next;
            // Scroll easing can briefly deliver identical frames. Recheck
            // without scrolling again or accepting a weaker icon match.
            let mut pos = self.page.overlap(&page);
            for _ in 0..3 {
                if pos.is_ok() {
                    break;
                }
                self.shop.pause(60)?;
                page = Page::read(&self.shop.capture()?)?;
                pos = self.page.overlap(&page);
            }
            self.pos = pos?;
            if let Some(old) = carry {
                let offset = self.page.slots.len() - self.pos;
                let moved = self.page.slots[offset..]
                    .iter()
                    .zip(&page.slots)
                    .find(|(s, _)| s.x == old.x && s.y == old.y)
                    .map(|(_, s)| *s)
                    .ok_or("翻页后未找到原勾选物品")?;
                if !self.shop.capture()?.marked(moved) {
                    return Err("翻页后勾选状态已变化");
                }
                self.cursor.previous = Some(moved);
            }
            self.page = page;
            self.pages += 1;
        }
        let item = (self.index, self.page.slots[self.pos]);
        self.index += 1;
        self.pos += 1;
        Ok(Some(item))
    }
    fn progress(&mut self, current: usize, completed: usize) -> Result {
        println!(
            "__MAAPETIT_PROGRESS_V1__{}",
            json!({"request":self.request,"current":current,"completed":completed})
        );
        Ok(())
    }
    fn inspect(&mut self, index: usize, slot: &Slot) -> Result<Option<Dish>> {
        let target = self
            .plan
            .map(|p| p.get(&index).ok_or("选择位置失效"))
            .transpose()?;
        let fresh = match self.cursor.ready.take() {
            Some(frame) => frame,
            None => self.shop.capture()?,
        };
        if !fresh.consumables()
            || fresh.menu()
            || !grid::similar(
                &icon(fresh.pixels(), *slot),
                &self.page.icons[self.pos - 1],
                24.,
            )
        {
            return Err("背包内容已变化");
        }
        self.wait_for_hover(&fresh, *slot)?;
        let dish =
            self.shop
                .inspect_food(index, *slot, &fresh, self.names, target, &mut self.cursor)?;
        self.picker_closed = dish.as_ref().is_some_and(|d| {
            d.prices.len() > 1 && target.is_none_or(|t| t.keep.len() < d.prices.len())
        });
        Ok(dish)
    }
    fn recover(&mut self, slot: &Slot, _: &&'static str) -> Result<bool> {
        self.clear_previous()?;
        let f = self.shop.capture()?;
        Ok(f.shop() && f.empty() && !f.marked(*slot))
    }
    fn invalid(msg: &'static str) -> &'static str {
        msg
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn page(values: &[u8]) -> Page {
        let slots = (0..values.len() * 4)
            .map(|i| Slot {
                x: 921 + 70 * (i % 4),
                y: 100 + 70 * (i / 4),
            })
            .collect();
        let icons = values
            .iter()
            .flat_map(|&value| vec![vec![value; 32 * 32 * 3]; 4])
            .collect();
        Page {
            areas: values
                .iter()
                .flat_map(|&v| vec![vec![v; 56 * 56 * 3]; 4])
                .collect(),
            slots,
            icons,
            image: vec![],
        }
    }

    #[test]
    fn only_a_unique_suffix_can_set_the_next_physical_slot() {
        let first = page(&[30, 100, 200]);
        assert_eq!(first.overlap(&page(&[103, 201, 10])), Ok(8));
        assert!(first.overlap(&page(&[100, 20, 200])).is_err());
        assert!(page(&[10, 10, 10]).overlap(&page(&[10, 10, 50])).is_err());
    }
}
