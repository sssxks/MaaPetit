use super::{Dish, FoodShop, FoodSlot, FoodView, Result, Target, view};
use petit_task::{dish_amount, verify_prices};

impl FoodShop<'_> {
    fn remove(&mut self, slot: &FoodSlot) -> Result<()> {
        let [x, y] = slot.center;
        // The picker fade can swallow the first tap. Retry only on a
        // fresh shop frame that still shows this stack's minus badge.
        for _ in 0..2 {
            let f = view(&self.screen.frame);
            if !f.shop() || f.filter() || !f.selected(slot) || !f.details() {
                return Err("请检查待售列表，未能确认选中标记".into());
            }
            self.screen.tap([x + 12, y - 21])?;
            if self
                .screen
                .wait(245, |f| f.shop() && !f.filter() && !f.selected(slot))?
            {
                return Ok(());
            }
        }
        Err("未能取消当前选择，请检查待售列表".into())
    }

    fn details<'a>(&'a self, slot: &FoodSlot) -> Result<FoodView<'a>> {
        let f = view(&self.screen.frame);
        (f.shop() && !f.filter() && f.details() && f.selected(slot))
            .then_some(f)
            .ok_or_else(|| "未看到所选料理详情".into())
    }

    fn read_dish(
        &mut self,
        index: usize,
        slot: &FoodSlot,
        target: Option<&Target>,
    ) -> Result<Option<Dish>> {
        let mut name = None;
        let mut stamina = None;
        let mut bill = None;
        for trial in 0..3 {
            if trial > 0 {
                self.screen.capture(12)?;
            }
            self.details(slot)?;
            let f = view(&self.screen.frame);
            name = name.or_else(|| f.recipe(self.reader, self.names));
            if name.is_none() {
                continue;
            }
            stamina = stamina.or_else(|| f.strength(self.reader));
            bill = bill.or_else(|| f.bill(self.reader));
            if stamina.is_some() && bill.is_some() {
                break;
            }
        }
        let (Some(name), Some(stamina), Some((count, total))) = (name, stamina, bill) else {
            return Ok(None);
        };
        if let Some(t) = target {
            let prev = t.dish;
            if name != prev.name
                || stamina != prev.stamina
                || slot.buff != prev.buff
                || slot.perfect != prev.perfect
            {
                return Err("料理或品质已变化，请重新扫描".into());
            }
            verify_prices(&prev.prices, count, total, None)?;
            // A fully retained stack only contributes to the reserve.
            if t.keep.len() == count {
                return Ok(Some(prev.clone()));
            }
        }
        let prices = if count == 1 {
            vec![u32::try_from(total).map_err(|_| "价格异常")?]
        } else {
            self.picker(count, total, target)?
        };
        if let Some(t) = target {
            let wanted = dish_amount(&prices, &t.keep);
            let mut matches = false;
            for trial in 0..4 {
                if trial > 0 {
                    self.screen.capture(12)?
                }
                self.details(slot)?;
                if view(&self.screen.frame).bill(self.reader) == Some(wanted) {
                    matches = true;
                    break;
                }
            }
            if !matches {
                return Err("勾选份数或小计不符".into());
            }
        }
        Ok(Some(Dish {
            slot: index,
            name: name.into(),
            stamina,
            buff: slot.buff,
            perfect: slot.perfect,
            prices,
        }))
    }

    pub(super) fn inspect(
        &mut self,
        index: usize,
        slot: &FoodSlot,
        target: Option<&Target>,
        retain: bool,
    ) -> Result<Option<Dish>> {
        if slot.disabled {
            return Ok(None);
        }
        let f = view(&self.screen.frame);
        if !f.shop() || f.filter() || f.selected(slot) {
            return Err("背包或选择状态已变化".into());
        }
        self.screen.tap(slot.center)?;
        if !self
            .screen
            .wait(660, |f| f.shop() && f.selected(slot) && f.details())?
        {
            let f = view(&self.screen.frame);
            if target.is_none() && f.shop() && f.empty() && !f.selected(slot) {
                return Ok(None);
            }
            if f.shop() && f.selected(slot) {
                self.remove(slot)?
            }
            return Err("无法打开物品详情".into());
        }
        let dish = self.read_dish(index, slot, target);
        let keep_selected = retain
            && matches!(dish, Ok(Some(_)))
            && target.is_some_and(|t| t.keep.len() != t.dish.prices.len());
        if !keep_selected {
            // Only inject a removal if a fresh game view still identifies
            // this selection. Never touch a modal or a foreign window.
            self.screen.capture(0)?;
            if view(&self.screen.frame).shop() && view(&self.screen.frame).selected(slot) {
                self.remove(slot)?;
            } else if dish.is_ok() {
                return Err("选择标记已变化，请检查待售列表".into());
            }
        }
        dish
    }
}
