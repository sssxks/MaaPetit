use super::*;
use crate::actions::claim::local_ocr::crop;
use petit_task::{dish_amount, verify_prices};

impl View<'_> {
    pub(super) fn marked(&self, s: Slot) -> bool {
        let mut cols = [false; 35];
        let mut n = 0;
        for (i, [b, g, r]) in patch(self.pixels(), [s.x - 2, s.y - 35, 35, 26]).enumerate() {
            if r > 195 && g < 157 && b < 109 {
                n += 1;
                cols[i % 35] = true
            }
        }
        n > 120 && cols.into_iter().filter(|&v| v).count() >= 14
    }
    fn quality(&self, s: Slot) -> (bool, bool) {
        let buff = colors(self.pixels(), [s.x - 31, s.y - 31, 21, 21])
            .filter(|&[h, s, v]| (33..=85).contains(&h) && s >= 85 && v >= 125)
            .count()
            > 80;
        let cream = patch(self.pixels(), [s.x - 24, s.y + 10, 10, 8])
            .filter(|&[b, g, r]| (150..=230).contains(&b) && g >= 212 && r >= 230)
            .count();
        let rim = patch(self.pixels(), [s.x - 30, s.y + 10, 20, 20])
            .filter(|&[b, g, r]| r.saturating_sub(b) > 110 && g.saturating_sub(b) > 65)
            .count();
        (buff, cream > 24 && rim > 60)
    }
    fn bill(&self) -> Option<(usize, u64)> {
        read_bill(self.pixels(), &mut self.reader.borrow_mut())
    }
    pub(super) fn panel(&self) -> bool {
        patch(self.pixels(), [578, 250, 7, 74]).all(|p| p.iter().all(|&v| v > 170))
    }
    fn toast(&self) -> bool {
        patch(self.pixels(), [520, 155, 240, 30])
            .filter(|p| p.iter().all(|&v| v > 180))
            .nth(230)
            .is_some()
    }
    fn refused(&self) -> bool {
        self.toast()
            && self
                .text([370, 111, 540, 125])
                .is_some_and(|s| market_refusal(&s))
    }
    fn title(&self) -> Option<String> {
        self.text([570, 187, 310, 60])
            .filter(|s| s.chars().any(char::is_alphabetic))
    }
}

// A wrapped title must go through the full detector. A single line
// from it may be a valid but different recipe.
fn read_label<'a>(
    pixels: &Pixels,
    reader: &mut Reader,
    names: &'a RecipeNames,
) -> Option<(&'a str, u32)> {
    if patch(pixels, [610, 207, 240, 9]).any(|[_, _, r]| r < 150) {
        return None;
    }
    let mut line = |rect| reader.line_above(&crop(pixels.as_flattened(), rect), 0.95);
    let title = line([578, 211, 299, 32])?;
    let name = names.lookup(&title)?;
    let rect = if title.is_ascii() {
        [646, 282, 172, 29]
    } else {
        [663, 284, 138, 25]
    };
    let stamina = petit_hud::dish_stamina(&line(rect)?)?;
    (stamina > 0).then_some((name, stamina))
}

fn read_bill(pixels: &Pixels, reader: &mut Reader) -> Option<(usize, u64)> {
    let mut badges = detail::blobs(pixels, [600, 389, 265, 55], |[h, s, v]| {
        (15..=32).contains(&h) && s >= 110 && v >= 150
    })
    .filter(|&([_, _, w, h], _)| w >= 44 && (22..=39).contains(&h));
    let ([x, y, w, h], _) = badges.next()?;
    if badges.next().is_some() {
        return None;
    }
    let digits = |region: Region| {
        let [_, _, w, h] = region;
        if h > 28 {
            return None;
        }
        let mut out = image::GrayImage::from_pixel((w + 2) as u32, 28, image::Luma([255]));
        for (i, [_, s, v]) in colors(pixels, region).enumerate() {
            if v > 210 && s < 80 {
                out.put_pixel(
                    (1 + i % w) as u32,
                    ((28 - h) / 2 + i / w) as u32,
                    image::Luma([0]),
                );
            }
        }
        Some(out)
    };
    if let (Some(q), Some(amount)) = (
        digits(detail::quantity_box(pixels)?),
        digits([x + 25, y + 3, w - 27, h - 6]),
    ) {
        if let Some(pair) = read_numbers(reader, &[q, amount], true) {
            if pair[0] <= 99 {
                return Some((pair[0] as usize, u64::from(pair[1])));
            }
        }
    }
    let count = detail::slider(pixels, reader)?;
    let total = reader.line(&crop(pixels.as_flattened(), [x + 25, y, w - 24, h]))?;
    Some((count as usize, total.trim().parse().ok()?))
}
fn market_refusal(text: &str) -> bool {
    let text = detail::compact(text).replace(['\'', '’'], "");
    (text.contains("todaysgreenmarket") && text.contains("cannotbesold"))
        || (text.contains("今日菜市")
            && ["无法", "不能", "不可", "暂不收购"]
                .iter()
                .any(|t| text.contains(t)))
}

impl Shop<'_> {
    fn read_food<'a>(
        &'a self,
        mut dish: Dish,
        s: Slot,
        names: &RecipeNames,
        target: Option<&Target>,
        cursor: &mut ScanCursor<'a>,
        before: &View<'_>,
    ) -> Result<Option<Dish>> {
        // The detail card itself is bright below y=187. Compare the text
        // band above it and only OCR a new notification, never the old one.
        let band = |f: &View<'_>| grid::fingerprint(f.pixels(), [520, 155, 240, 30]);
        let background = band(before);
        let f = self.until(
            |f| {
                f.panel() && f.marked(s)
                    || target.is_none()
                        && !f.marked(s)
                        && !grid::similar(&band(f), &background, 15.)
                        && f.refused()
                        && !before.refused()
            },
            "未看到料理详情",
        )?;
        if !f.marked(s) {
            return Ok(None);
        }
        let (mut bill, label) = {
            let pixels = f.pixels();
            let mut reader = self.reader.borrow_mut();
            let reader = &mut *reader;
            petit_task::read_while_releasing(
                &mut cursor.previous,
                move || (read_bill(pixels, reader), read_label(pixels, reader, names)),
                |&old| -> Result {
                    if !f.marked(old) {
                        return Err("上一格勾选状态已变化");
                    }
                    self.click(old.x + 15, old.y - 22)?;
                    // ScanCursor.focus separates the next click by one
                    // game frame. The old marker can fade while a read-only
                    // picker opens. Verify it before moving to another tile.
                    cursor.ready = Some(self.capture()?);
                    Ok(())
                },
            )?
        };
        let (name, stamina) = if let Some(label) = label {
            label
        } else {
            let title = f.title().ok_or("未读到料理名称")?;
            let Some(name) = names.lookup(&title) else {
                let second = self.capture()?;
                if target.is_none() && second.marked(s) && second.title().as_deref() == Some(&title)
                {
                    return Ok(None);
                }
                return Err("未能核对料理名称");
            };
            let stamina = f
                .text([595, 276, 280, 50])
                .as_deref()
                .and_then(petit_hud::dish_stamina)
                .filter(|&v| v > 0)
                .ok_or("未读到料理力气")?;

            (name, stamina)
        };
        dish.name = name.to_owned();
        dish.stamina = stamina;
        if bill.is_none() {
            self.until(
                |fresh| {
                    if !fresh.panel() || !fresh.marked(s) {
                        return false;
                    }
                    bill = fresh.bill();
                    bill.is_some()
                },
                "未识别到数量或售价",
            )?;
        }
        let (count, total) = bill.ok_or("未识别到数量或售价")?;
        if !(1..=99).contains(&count) || total == 0 {
            return Err("数量或价格异常");
        }
        if let Some(t) = target {
            let old = &t.dish;
            if old.name != name
                || old.stamina != dish.stamina
                || old.buff != dish.buff
                || old.perfect != dish.perfect
            {
                return Err("料理或品质发生变化");
            }
            verify_prices(&old.prices, count, total, None)?;
            if t.keep.len() == count {
                return Ok(Some(old.clone()));
            }
        }
        dish.prices = if count == 1 {
            vec![u32::try_from(total).map_err(|_| "单价异常")?]
        } else {
            self.pick(s, count, total, target, &mut cursor.ready)?
        };
        if let Some(t) = target {
            let wanted = dish_amount(&dish.prices, &t.keep);
            self.until(
                |f| f.panel() && f.marked(s) && f.bill() == Some(wanted),
                "勾选数量或价格不符",
            )?;
        }
        Ok(Some(dish))
    }
    pub(super) fn inspect_food<'a>(
        &'a self,
        index: usize,
        s: Slot,
        before: &View<'_>,
        names: &RecipeNames,
        target: Option<&Target>,
        cursor: &mut ScanCursor<'a>,
    ) -> Result<Option<Dish>> {
        if before.marked(s) || before.picker() {
            return Err("已有勾选或弹窗");
        }
        let (buff, perfect) = before.quality(s);
        let dish = Dish {
            slot: index,
            name: String::new(),
            buff,
            perfect,
            prices: vec![],
            stamina: 0,
        };
        self.click(s.x, s.y)?;
        let old = cursor.previous;
        let result = self.read_food(dish, s, names, target, cursor, before);
        if target.is_some_and(|t| t.keep.len() < t.dish.prices.len())
            && matches!(result, Ok(Some(_)))
        {
            return result;
        }
        // A successful release or picker dismissal already produced the
        // current frame. Never reuse one across errors or preselection.
        let mut frame = match cursor.ready.take() {
            Some(v) if target.is_none() && result.is_ok() => v,
            _ => self.capture()?,
        };
        if let Some(old) = old.filter(|_| cursor.previous.is_none()) {
            if frame.marked(old) {
                frame = self.until(
                    |v| !v.picker() && !v.marked(old) && v.marked(s) && v.panel(),
                    "未能切换料理",
                )?;
            }
        }
        if !frame.picker() && frame.marked(s) && frame.panel() {
            if target.is_none() && result.is_ok() {
                cursor.previous = Some(s);
                cursor.ready = Some(frame);
                return result;
            }
            self.click(s.x + 15, s.y - 22)?;
            self.until(|f| !f.marked(s) && !f.picker(), "未能取消勾选")?;
        } else if matches!(result, Ok(Some(_))) {
            return Err("请检查待售列表");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusal_requires_both_market_and_sale_denial() {
        assert!(market_refusal("This crop cannot be sold at Glenn's Goods right now because Today's Greenmarket is purchasing it in bulk."));
        assert!(market_refusal("今日菜市正在收购，暂时无法出售"));
        assert!(!market_refusal(
            "Today's Greenmarket is purchasing it in bulk"
        ));
        assert!(!market_refusal("This crop cannot be sold"));
    }
}
