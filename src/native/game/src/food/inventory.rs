use super::{Dish, FoodGrid, FoodShop, FoodSlot, Result, Target, view};
use petit_task::{DishInventory, DishScan, scan_inventory};
use std::collections::BTreeMap;

struct Backpack<'s, 'h, 'p> {
    shop: &'s mut FoodShop<'h>,
    targets: Option<BTreeMap<usize, Target<'p>>>,
    retain: bool,
    page: FoodGrid,
    offset: usize,
    position: usize,
    pages: usize,
}

pub(super) fn scan(
    shop: &mut FoodShop<'_>,
    targets: Option<BTreeMap<usize, Target<'_>>>,
    retain: bool,
) -> Result<DishScan<Dish>> {
    let required = targets.as_ref().map(|m| m.keys().copied().collect());
    let page = shop.first_page()?;
    let mut backpack = Backpack {
        shop,
        targets,
        retain,
        page,
        offset: 0,
        position: 0,
        pages: 1,
    };
    scan_inventory(&mut backpack, required)
}

impl DishInventory for Backpack<'_, '_, '_> {
    type Slot = FoodSlot;
    type Dish = Dish;
    type Error = String;

    fn next_slot(&mut self) -> Result<Option<(usize, FoodSlot)>> {
        loop {
            if let Some(slot) = self.page.0.get(self.position) {
                let index = self.offset + self.position;
                self.position += 1;
                return Ok(Some((index, slot.clone())));
            }
            self.shop.clear_previous()?;
            let next = self.shop.scroll_grid(false)?;
            if self.page.still(&next) {
                if self.targets.is_none()
                    && !view(&self.shop.screen.frame).clear_list(self.shop.reader)
                {
                    return Err("请检查待售列表".into());
                }
                return Ok(None);
            }
            if self.pages >= 48 {
                return Err("背包翻页未能到达末尾".into());
            }
            self.position = self
                .page
                .overlap(&next)
                .ok_or("背包翻页无法对齐，请重新扫描")?;
            self.offset += self.page.0.len() - self.position;
            self.page = next;
            self.pages += 1;
        }
    }

    fn progress(&mut self, slot: usize, verified: usize) -> Result<()> {
        self.shop.screen.device.progress(slot, verified);
        Ok(())
    }

    fn inspect(&mut self, index: usize, slot: &FoodSlot) -> Result<Option<Dish>> {
        let target = self
            .targets
            .as_ref()
            .map(|m| m.get(&index).ok_or("逐份选择无效"))
            .transpose()?;
        self.shop
            .inspect(index, slot, target, self.retain)
            .map_err(|e| format!("第 {} 格，{e}", index + 1))
    }

    fn recover(&mut self, slot: &FoodSlot, _: &String) -> Result<bool> {
        let shop = &mut self.shop;
        shop.screen.capture(0)?;
        let frame = view(&shop.screen.frame);
        if frame.picker() || frame.filter() || !frame.sale_screen(shop.reader) {
            return Ok(false);
        }
        shop.clear_previous()?;
        let frame = view(&shop.screen.frame);
        Ok(!frame.selected(slot)
            && frame.clear_list(shop.reader)
            && frame.grid().is_some_and(|now| self.page.still(&now)))
    }

    fn invalid(message: &'static str) -> String {
        message.to_owned()
    }
}

impl FoodShop<'_> {
    fn stable_grid(&mut self) -> Result<FoodGrid> {
        let mut last: Option<FoodGrid> = None;
        for i in 0..22 {
            self.screen.capture(if i == 0 { 95 } else { 45 })?;
            let frame = view(&self.screen.frame);
            if frame.shop()
                && !frame.filter()
                && let Some(grid) = frame.grid()
            {
                if last.as_ref().is_some_and(|before| before.still(&grid)) {
                    return Ok(grid);
                }
                last = Some(grid);
            } else {
                last = None;
            }
        }
        Err("未找到稳定的料理列表".into())
    }

    fn scroll_grid(&mut self, back: bool) -> Result<FoodGrid> {
        if !view(&self.screen.frame).shop() || view(&self.screen.frame).filter() {
            return Err("商店界面已变化".into());
        }
        let (from, to) = if back { (125, 452) } else { (452, 198) };
        self.screen.send([1024, from], [1024, to], 190, 112)?;
        self.stable_grid()
    }

    fn first_page(&mut self) -> Result<FoodGrid> {
        if !view(&self.screen.frame).consumables() {
            self.screen.tap([1227, 155])?;
            if !self
                .screen
                .wait(800, |f| f.shop() && f.consumables() && f.empty())?
            {
                return Err("未能切换到消耗品".into());
            }
        }
        if !view(&self.screen.frame).filter() {
            self.screen.tap([976, 541])?;
            if !self.screen.wait(800, |f| f.shop() && f.filter())? {
                return Err("未能打开筛选菜单".into());
            }
        }
        self.screen.send([977, 473], [977, 255], 162, 102)?;
        let mut food = false;
        for i in 0..6 {
            self.screen.capture(if i == 0 { 97 } else { 45 })?;
            let f = view(&self.screen.frame);
            if !f.shop() || !f.filter() {
                return Err("筛选菜单已关闭".into());
            }
            if f.food_label(self.reader) {
                food = true;
                break;
            }
        }
        if !food {
            return Err("未识别到食物筛选".into());
        }
        self.screen.tap([976, 426])?;
        let mut page = self.stable_grid()?;
        // Tapping Food while it is already active preserves the offset.
        for _ in 0..24 {
            let next = self.scroll_grid(true)?;
            if next.still(&page) {
                if !view(&self.screen.frame).clear_list(self.reader) {
                    return Err("请先清空待售列表".into());
                }
                return Ok(next);
            }
            page = next;
        }
        Err("背包没有回到顶部".into())
    }
}
