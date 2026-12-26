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
    image: Vec<u8>,
}
fn icon(p: &Pixels, s: Slot) -> Vec<u8> {
    grid::fingerprint(p, [s.x - 16, s.y - 16, 32, 32])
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
        Ok(Self {
            slots,
            icons,
            image: grid::fingerprint(pixels, [884, 55, 292, 570]),
        })
    }
    fn overlap(&self, next: &Self) -> Result<usize> {
        let mut matches = (0..self.slots.len()).step_by(4).filter_map(|i| {
            let len = self.slots.len() - i;
            if len > next.slots.len() {
                return None;
            }
            let shift = self.slots[i].y.checked_sub(next.slots[0].y)?;
            if !(1..=365).contains(&shift) {
                return None;
            }
            (0..len)
                .all(|j| {
                    self.slots[i + j].y.abs_diff(next.slots[j].y + shift) <= 9
                        && grid::similar(&self.icons[i + j], &next.icons[j], 25.)
                })
                .then_some(len)
        });
        let n = matches.next().ok_or("背包翻页无法对齐")?;
        if matches.next().is_some() {
            return Err("翻页位置不唯一");
        }
        Ok(n)
    }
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
}
impl<'a, 's> Backpack<'a, 's> {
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
        })
    }
}
impl DishInventory for Backpack<'_, '_> {
    type Slot = Slot;
    type Dish = Dish;
    type Error = &'static str;
    fn next_slot(&mut self) -> Result<Option<(usize, Slot)>> {
        while self.pos == self.page.slots.len() {
            self.clear_previous()?;
            self.picker_closed = false;
            if self.pages >= 30 {
                return Err("背包翻页次数超限");
            }
            if self.plan.is_none() && !self.shop.capture()?.empty() {
                return Err("翻页前待售列表未清空");
            }
            let (next, _) = self.shop.scroll_food(&self.page.image, -5)?;
            if grid::similar(&self.page.image, &next.image, 3.) {
                return Ok(None);
            }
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
                        && !v.marked(*slot)
                        && (start.elapsed() >= Duration::from_millis(300)
                            || !grid::similar(&before, &grid::fingerprint(v.pixels(), region), 1.5))
                },
                "未返回背包",
            )?;
        }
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
            .flat_map(|&value| vec![vec![value]; 4])
            .collect();
        Page {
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
