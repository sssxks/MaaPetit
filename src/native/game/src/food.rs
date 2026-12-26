//! Glenn's Goods on touch. The host captures the foreground game, injects
//! gestures and reports progress. This adapter never submits a sale.
mod inventory;
mod picker;
mod stack;

use petit_hud::{FoodGrid, FoodSlot, FoodView, Gesture, LineReader, RecipeNames};
use petit_task::{DishStock, dish_checks};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, String>;

pub trait FoodDevice {
    fn capture(&mut self, delay_ms: u32, pixels: &mut [u32]) -> bool;
    fn gesture(&mut self, gesture: Gesture) -> bool;
    fn progress(&mut self, slot: usize, checked: usize);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dish {
    pub slot: usize,
    pub name: String,
    pub stamina: u32,
    pub buff: bool,
    pub perfect: bool,
    pub prices: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
pub struct FoodInventory {
    // This field stays in app-private storage. Never log it or display it.
    pub account: String,
    pub dishes: Vec<Dish>,
    pub skipped: usize,
}

#[derive(Deserialize)]
pub struct FoodSelection {
    pub inventory: FoodInventory,
    pub sell: BTreeMap<String, Vec<usize>>,
    pub reserve: u64,
}

struct Target<'a> {
    dish: &'a Dish,
    keep: BTreeSet<usize>,
}

impl FoodSelection {
    fn checks(&self) -> Result<BTreeMap<usize, Target<'_>>> {
        let stock = self.inventory.dishes.iter().map(|d| DishStock {
            slot: d.slot,
            count: d.prices.len(),
            stamina: d.stamina,
        });
        let mut checks = dish_checks(stock, &self.sell, self.reserve)?;
        let mut targets = BTreeMap::new();
        for dish in &self.inventory.dishes {
            if let Some(keep) = checks.remove(&dish.slot) {
                if dish.name.is_empty() || dish.prices.contains(&0) {
                    return Err("料理扫描记录无效".into());
                }
                targets.insert(dish.slot, Target { dish, keep });
            }
        }
        Ok(targets)
    }
}

pub enum FoodJob<'a> {
    Scan,
    Select(&'a FoodSelection),
    /// Exercise the real per-serving selection and final bill, then
    /// remove each selection before proceeding to the next stack.
    Rehearse(&'a FoodSelection),
}

pub struct FoodShop<'a> {
    screen: ShopScreen<'a>,
    spare: Vec<u32>,
    previous: Option<FoodSlot>,
    reader: &'a mut (dyn LineReader + Send),
    names: &'a RecipeNames,
}

struct ShopScreen<'a> {
    device: &'a mut dyn FoodDevice,
    frame: Vec<u32>,
}

fn view(frame: &[u32]) -> FoodView<'_> {
    FoodView::new(frame).expect("fixed touch frame")
}

fn physical([x, y]: [usize; 2]) -> [i32; 2] {
    [x, y].map(|v| ((v * 15 + 4) / 8) as i32)
}

impl<'a> FoodShop<'a> {
    pub fn new(
        device: &'a mut dyn FoodDevice,
        reader: &'a mut (dyn LineReader + Send),
        names: &'a RecipeNames,
    ) -> Self {
        Self {
            previous: None,
            spare: Vec::new(),
            screen: ShopScreen {
                device,
                frame: vec![0; 1280 * 576],
            },
            reader,
            names,
        }
    }
}

impl ShopScreen<'_> {
    fn capture(&mut self, delay: u32) -> Result<()> {
        if !self.device.capture(delay, &mut self.frame) {
            return Err("已停止，请检查游戏是否在前台".into());
        }
        Ok(())
    }

    // The capture host discards queued frames at every input boundary.
    // Follow fresh frames to a positive cue instead of predicting animation length.
    fn wait(
        &mut self,
        timeout_ms: u64,
        mut ready: impl FnMut(FoodView<'_>) -> bool,
    ) -> Result<bool> {
        let start = std::time::Instant::now();
        loop {
            self.capture(0)?;
            if ready(view(&self.frame)) {
                return Ok(true);
            }
            if start.elapsed().as_millis() >= u128::from(timeout_ms) {
                return Ok(false);
            }
        }
    }

    fn send(&mut self, from: [usize; 2], to: [usize; 2], duration: u32, hold: u32) -> Result<()> {
        // Only the filter may be tapped in the footer, well to the right
        // of the Sell button. This also excludes the Buy and close buttons.
        if [from, to]
            .into_iter()
            .any(|[x, y]| !(337..=1255).contains(&x) || y < 62 || y > 490 && [x, y] != [976, 541])
        {
            return Err("操作位置超出选择区域".into());
        }
        if !self.device.gesture(Gesture {
            from: physical(from),
            to: physical(to),
            duration,
            hold,
            settle: 0,
        }) {
            return Err("触屏操作已中断".into());
        }
        Ok(())
    }

    fn tap(&mut self, p: [usize; 2]) -> Result<()> {
        self.send(p, p, 12, 0)
    }
}

impl FoodShop<'_> {
    /// Read the header and the disabled sell control before any input.
    /// Confirm the complete account twice, never infer missing digits.
    pub fn account(&mut self) -> Result<String> {
        let mut previous = None;
        for _ in 0..4 {
            self.screen.capture(65)?;
            let img = view(&self.screen.frame);
            if !img.sale_screen(self.reader) {
                return Err("请先打开格连商店的出售页面".into());
            }
            if !img.clear_list(self.reader) {
                return Err("请先清空待售列表".into());
            }
            let current = img.account(self.reader);
            if let Some(id) = &current
                && previous.as_ref() == Some(id)
            {
                return Ok(id.clone());
            }
            previous = current;
        }
        Err("未能确认当前游戏账号".into())
    }

    pub fn run(&mut self, job: FoodJob<'_>) -> Result<FoodInventory> {
        let account = self.account()?;
        let mut targets = match job {
            FoodJob::Scan => None,
            FoodJob::Select(plan) | FoodJob::Rehearse(plan) => {
                if plan.inventory.account != account {
                    return Err("账号已变化，请重新扫描".into());
                }
                Some(plan.checks()?)
            }
        };
        let mut inventory = FoodInventory {
            account,
            dishes: vec![],
            skipped: 0,
        };
        let retain = matches!(job, FoodJob::Select(_));
        let mut page = self.first_page()?;
        let mut offset = 0;
        let mut overlap = 0;
        for _ in 0..48 {
            for (j, slot) in page.0.iter().enumerate().skip(overlap) {
                let index = offset + j;
                let target = match &mut targets {
                    Some(plan) => match plan.remove(&index) {
                        Some(t) => Some(t),
                        None => continue,
                    },
                    None => None,
                };
                self.screen
                    .device
                    .progress(index + 1, inventory.dishes.len());
                let step = self.inspect(index, slot, target.as_ref(), retain);
                if step.is_err() && targets.is_none() {
                    self.clear_previous()?;
                }
                match step.map_err(|e| format!("第 {} 格，{e}", index + 1))? {
                    Some(dish) => inventory.dishes.push(dish),
                    None if target.is_none() => inventory.skipped += 1,
                    None => return Err(format!("第 {} 格已变化，请重新扫描", index + 1)),
                }
                if targets.as_ref().is_some_and(BTreeMap::is_empty) {
                    return Ok(inventory);
                }
            }
            self.clear_previous()?;
            let next = self.scroll_grid(false)?;
            if page.still(&next) {
                if targets.is_some() {
                    return Err("未找到全部待核对料理".into());
                }
                if !view(&self.screen.frame).clear_list(self.reader) {
                    return Err("请检查待售列表".into());
                }
                return Ok(inventory);
            }
            overlap = page.overlap(&next).ok_or("背包翻页无法对齐，请重新扫描")?;
            offset += page.0.len() - overlap;
            page = next;
        }
        Err("背包翻页未能到达末尾".into())
    }
}
