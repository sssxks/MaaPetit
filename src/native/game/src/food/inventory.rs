use super::{FoodGrid, FoodShop, Result, view};

impl FoodShop<'_> {
    fn stable_grid(&mut self) -> Result<FoodGrid> {
        let mut last: Option<FoodGrid> = None;
        for i in 0..22 {
            self.screen.capture(if i == 0 { 155 } else { 72 })?;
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

    pub(super) fn scroll_grid(&mut self, back: bool) -> Result<FoodGrid> {
        if !view(&self.screen.frame).shop() || view(&self.screen.frame).filter() {
            return Err("商店界面已变化".into());
        }
        let (from, to) = if back { (125, 452) } else { (452, 198) };
        self.screen.send([1024, from], [1024, to], 320, 205)?;
        self.stable_grid()
    }

    pub(super) fn first_page(&mut self) -> Result<FoodGrid> {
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
        self.screen.send([977, 473], [977, 255], 260, 170)?;
        let mut food = false;
        for i in 0..6 {
            self.screen.capture(if i == 0 { 220 } else { 90 })?;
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
