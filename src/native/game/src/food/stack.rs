use super::{Dish, FoodShop, FoodSlot, FoodView, Result, Target, view};
use petit_task::{dish_amount, verify_prices};

use super::ShopScreen;
use petit_hud::{LineReader, RecipeNames};

struct Label<'n> {
    name: &'n str,
    stamina: u32,
    count: usize,
    total: u64,
}

enum Item<'n> {
    Recipe(Label<'n>),
    Other(String),
}

fn label<'n>(
    frame: FoodView<'_>,
    names: &'n RecipeNames,
    reader: &mut dyn LineReader,
) -> Option<Item<'n>> {
    let title = frame.title(reader)?;
    let Some(name) = names.lookup(&title) else {
        return Some(Item::Other(title));
    };
    let stamina = frame.strength(reader)?;
    let (count, total) = frame.bill(reader)?;
    Some(Item::Recipe(Label {
        name,
        stamina,
        count,
        total,
    }))
}

impl ShopScreen<'_> {
    fn remove(&mut self, slot: &FoodSlot) -> Result<()> {
        let [x, y] = slot.center;
        // The picker fade can swallow the first tap. Retry only on a
        // fresh shop frame that still shows this stack's minus badge.
        for _ in 0..2 {
            let f = view(&self.frame);
            if !f.shop() || f.filter() || !f.selected(slot) || !f.details() {
                return Err("请检查待售列表，未能确认选中标记".into());
            }
            self.tap([x + 12, y - 21])?;
            if self.wait(245, |f| f.shop() && !f.filter() && !f.selected(slot))? {
                return Ok(());
            }
        }
        Err("未能取消当前选择，请检查待售列表".into())
    }
}
impl<'a> FoodShop<'a> {
    pub(super) fn clear_previous(&mut self) -> Result<()> {
        if let Some(slot) = self.previous.take() {
            if view(&self.screen.frame).selected(&slot) {
                self.screen.remove(&slot)?;
            }
            if !self
                .screen
                .wait(500, |f| f.shop() && !f.filter() && f.empty())?
            {
                return Err("翻页前待售列表没有清空".into());
            }
        }
        Ok(())
    }

    fn read_label(&mut self, slot: &FoodSlot) -> Result<Option<Label<'a>>> {
        self.details(slot)?;
        // As on desktop, keep the detail panel open between items. Once
        // the new badge appears, read that immutable frame while releasing
        // the old slot. Swap the capture buffers instead of copying pixels.
        let mut found = if let Some(prev) = self.previous.as_ref() {
            if !view(&self.screen.frame).selected(prev) {
                return Err("上一格勾选状态已变化".into());
            }
            let [x, y] = prev.center;
            self.spare.resize(self.screen.frame.len(), 0);
            std::mem::swap(&mut self.screen.frame, &mut self.spare);
            let reader = &mut *self.reader;
            let frame = view(&self.spare);
            let names = self.names;
            petit_task::read_while_releasing(
                &mut self.previous,
                move || label(frame, names, reader),
                |prev| -> Result<()> {
                    self.screen.tap([x + 12, y - 21])?;
                    if !self.screen.wait(400, |f| {
                        f.shop()
                            && !f.filter()
                            && !f.selected(prev)
                            && f.selected(slot)
                            && f.details()
                    })? {
                        return Err("未能从上一格切换到新料理".into());
                    }
                    Ok(())
                },
            )?
        } else {
            label(view(&self.screen.frame), self.names, self.reader)
        };
        // The Food filter includes raw ingredients. Only skip a title
        // outside the catalog if a second fresh frame agrees. A failed
        // quantity, stamina or price read must never turn into a skip.
        let mut other = None;
        for attempt in 0..3 {
            if attempt != 0 {
                self.screen.capture(0)?;
                self.details(slot)?;
                found = label(view(&self.screen.frame), self.names, self.reader);
            }
            match found.take() {
                Some(Item::Recipe(dish)) => return Ok(Some(dish)),
                Some(Item::Other(title)) if other.as_ref() == Some(&title) => return Ok(None),
                Some(Item::Other(title)) => other = Some(title),
                None => {}
            }
        }
        Err("未能读清物品名称、力气或小计".into())
    }

    fn details(&self, slot: &FoodSlot) -> Result<()> {
        let f = view(&self.screen.frame);
        (f.shop() && !f.filter() && f.details() && f.selected(slot))
            .then_some(())
            .ok_or_else(|| "未看到所选料理详情".into())
    }

    fn read_dish(
        &mut self,
        index: usize,
        slot: &FoodSlot,
        target: Option<&Target>,
    ) -> Result<Option<Dish>> {
        let Some(Label {
            name,
            stamina,
            count,
            total,
        }) = self.read_label(slot)?
        else {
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
        if !self.screen.wait(180, |f| f.shop() && f.selected(slot))? {
            let f = view(&self.screen.frame);
            if !f.shop()
                || f.filter()
                || f.selected(slot)
                || self.previous.as_ref().is_some_and(|p| !f.selected(p))
            {
                return Err("选中前背包状态已变化".into());
            }
            self.screen.tap(slot.center)?;
        }
        if !self
            .screen
            .wait(660, |f| f.shop() && f.selected(slot) && f.details())?
        {
            let f = view(&self.screen.frame);
            if f.shop() && f.selected(slot) {
                self.screen.remove(slot)?
            }
            return Err("无法打开物品详情".into());
        }
        let dish = self.read_dish(index, slot, target);
        if target.is_none() && dish.is_ok() {
            self.previous = Some(slot.clone());
            return dish;
        }
        let keep_selected = retain
            && matches!(dish, Ok(Some(_)))
            && target.is_some_and(|t| t.keep.len() != t.dish.prices.len());
        if !keep_selected {
            // Only inject a removal if a fresh game view still identifies
            // this selection. Never touch a modal or a foreign window.
            self.screen.capture(0)?;
            if view(&self.screen.frame).shop() && view(&self.screen.frame).selected(slot) {
                self.screen.remove(slot)?;
            } else if dish.is_ok() {
                return Err("选择标记已变化，请检查待售列表".into());
            }
        }
        dish
    }
}
