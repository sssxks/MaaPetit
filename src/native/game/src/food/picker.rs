use super::{FoodShop, Result, Target, view};
use petit_hud::Serving;
use petit_task::verify_prices;
type Rows = Vec<Vec<Serving>>;

fn checkmarks(rows: &[Vec<Serving>]) -> Vec<bool> {
    rows.iter().flatten().map(|item| item.checked).collect()
}

fn aligned(a: &[Vec<Serving>], b: &[Vec<Serving>], drift: usize) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|(p, q)| p.coin[1].abs_diff(q.coin[1]) <= drift)
        })
}

impl FoodShop<'_> {
    fn wait_rows(&mut self, initial: u32) -> Result<Rows> {
        let mut last = vec![];
        for k in 0..16 {
            self.capture(if k == 0 { initial } else { 61 })?;
            let f = view(&self.frame);
            if f.picker() {
                let rows = f.servings();
                if !rows.is_empty()
                    && aligned(&last, &rows, 1)
                    && checkmarks(&last) == checkmarks(&rows)
                {
                    return Ok(rows);
                }
                last = rows;
            } else {
                last.clear();
            }
        }
        Err("未识别到稳定的逐份价格列表".into())
    }

    fn adjust(&mut self, rows: &[Vec<Serving>], wanted: &[bool]) -> Result<()> {
        let mut changed = false;
        for (item, &check) in rows.iter().flatten().zip(wanted) {
            if item.checked != check {
                if changed {
                    self.capture(52)?;
                    let f = view(&self.frame);
                    if !f.picker() || !aligned(rows, &f.servings(), 8) {
                        return Err("勾选期间列表移动".into());
                    }
                }
                self.tap(item.center)?;
                changed = true;
            }
        }
        if changed
            && !self.wait(115, |f| {
                if !f.picker() {
                    return false;
                }
                let current = f.servings();
                aligned(rows, &current, 8) && checkmarks(&current) == wanted
            })?
        {
            return Err("未能核对逐份勾选状态".into());
        }
        Ok(())
    }

    fn read_prices(
        &mut self,
        count: usize,
        total: u64,
        target: Option<&Target>,
    ) -> Result<Vec<u32>> {
        let mut out = Vec::with_capacity(count);
        let mut rows = self.wait_rows(260)?;
        loop {
            let left = count - out.len();
            let len = left.min(14);
            if rows.len() != len.div_ceil(7)
                || rows[0].len() != len.min(7)
                || rows.iter().map(Vec::len).sum::<usize>() != len
            {
                return Err(format!(
                    "应显示 {len} 份，实际各行 {:?}",
                    rows.iter().map(Vec::len).collect::<Vec<_>>()
                ));
            }
            // All new rows start checked. The previous swipe must carry
            // exactly the tagged row forward, even with identical prices.
            let mut wanted = vec![true; len];
            if !out.is_empty() {
                wanted[6] = false;
            }
            if checkmarks(&rows) != wanted {
                return Err("未能确认逐份列表的重叠行".into());
            }
            let more = left > 14;
            let n = if more { 7 } else { left };
            let f = view(&self.frame);
            for (item, checked) in rows.iter().flatten().zip(&mut wanted).take(n) {
                let price = item
                    .unit_price(f, self.reader)
                    .ok_or_else(|| format!("未认出第 {} 份单价", out.len() + 1))?;
                *checked = true;
                if let Some(plan) = target {
                    if plan.dish.prices.get(out.len()) != Some(&price) {
                        return Err(format!("第 {} 份单价已变化", out.len() + 1));
                    }
                    *checked = !plan.keep.contains(&out.len());
                }
                out.push(price);
            }
            if more {
                wanted[13] = false;
            }
            self.adjust(&rows, &wanted)?;
            if !more {
                break;
            }
            let distance = rows[1][0].coin[1]
                // The game virtualizes two rows. With the first price
                // below y=228, the next row can be entirely absent.
                // Aim at y=204, allowing ~12px for touch slop.
                .checked_sub(192)
                .filter(|d| (46..=148).contains(d))
                .ok_or("翻页距离异常")?;
            self.send([627, 335], [627, 335 - distance], 240, 250)?;
            rows = self.wait_rows(113)?;
        }
        verify_prices(&out, count, total, target.map(|t| t.dish.prices.as_slice()))?;
        Ok(out)
    }

    pub(super) fn picker(
        &mut self,
        count: usize,
        total: u64,
        target: Option<&Target>,
    ) -> Result<Vec<u32>> {
        self.tap([867, 447])?;
        let result = self.read_prices(count, total, target);
        self.capture(0)?;
        if !view(&self.frame).picker() {
            return Err("逐份选择窗口已变化".into());
        }
        // Confirm applies the serving choices to this stack only. All
        // read-only scans, all errors and all full stacks use Cancel.
        let apply = result.is_ok() && target.is_some_and(|t| !t.keep.is_empty());
        self.tap(if apply { [744, 456] } else { [538, 456] })?;
        if !self.wait(211, |f| f.shop() && f.details() && !f.picker())? {
            return Err("未能返回料理详情".into());
        }
        result
    }
}
