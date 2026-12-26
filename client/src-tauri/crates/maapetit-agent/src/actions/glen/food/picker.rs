use super::*;
use crate::actions::claim::local_ocr::crop;
use image::GrayImage;
use petit_task::{
    scan_servings, with_price_queue, Paging, PriceQueue, PriceRead, ServingPage, ServingPicker,
};

struct Cell {
    x: usize,
    y: usize,
    price: GrayImage,
}
impl View<'_> {
    pub(super) fn picker(&self) -> bool {
        let brightness = |x, y| {
            patch(self.pixels(), [x, y, 6, 6])
                .flatten()
                .map(u32::from)
                .sum::<u32>()
                / 108
        };
        brightness(486, 550) < 105
            && brightness(705, 550) < 145
            && brightness(303, 215) > 185
            && brightness(962, 448) > 185
            && brightness(635, 508) > 185
    }
    fn cells(&self, count: usize) -> Option<Vec<Cell>> {
        if !self.picker() {
            return None;
        }
        let mut coins = detail::blobs(self.pixels(), [300, 250, 675, 226], |[h, s, v]| {
            (12..=32).contains(&h) && s >= 110 && v >= 165
        })
        .filter_map(|([x, y, w, h], area)| {
            if !(314..944).contains(&x)
                || !(264..=442).contains(&y)
                || !(14..=21).contains(&w)
                || !(14..=21).contains(&h)
                || area < 115
            {
                return None;
            }
            let right = x + w;
            let dx = (right as f32 - 361. + 46.).rem_euclid(91.5) - 46.;
            let green = |j: usize| self.pixels()[j * 1280 + x + w / 2][1];
            (dx.abs() < 14. && green(y - 3) > 180 && green(y + h + 2) > 180)
                .then_some((y + h / 2, right))
        })
        .collect::<Vec<_>>();
        coins.sort_unstable();
        let mut rows = Vec::new();
        for group in coins.chunk_by(|a, b| a.0.abs_diff(b.0) <= 4) {
            let mut row = Vec::new();
            for &(y, right) in group {
                let ink = |i: usize| {
                    patch(self.pixels(), [right + 1 + i, y - 8, 1, 17]).any(|p| p[2] < 155)
                };
                let mut cols = (0..48).filter(|&i| ink(i));
                if cols.next().is_none_or(|v| v > 6) {
                    continue;
                }
                let w = cols.next_back()? + 5;
                row.push(Cell {
                    x: right - 10 + w / 2,
                    y,
                    price: crop(self.frame.bgr(), [right + 1, y - 11, w, 22]),
                })
            }
            row.sort_by_key(|c| c.x);
            if !row.is_empty() {
                rows.push(row)
            }
        }
        let n = count.div_ceil(7);
        let mut out = vec![];
        for row in rows
            .into_iter()
            .rev()
            .take(n)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            if row.len() != (count - out.len()).min(7)
                || row
                    .iter()
                    .enumerate()
                    .any(|(i, c)| (c.x as f32 - 365. - 91.5 * i as f32).abs() > 12.)
            {
                return None;
            }
            out.extend(row);
        }
        (out.len() == count).then_some(out)
    }
    fn checked(&self, c: &Cell) -> bool {
        let area = [c.x - 37, c.y - 86, 75, 75];
        let paper = patch(self.pixels(), [area[0], area[1], 6, 6])
            .map(|p| u32::from(p[1]))
            .sum::<u32>()
            / 36;
        patch(self.pixels(), area)
            .enumerate()
            .filter(|(i, p)| {
                let r = (i % 75).abs_diff(37).pow(2) + (i / 75).abs_diff(37).pow(2);
                (676..=1444).contains(&r) && u32::from(p[1]) > paper + 10
            })
            .count()
            > 540
    }
}

struct Picker<'a, 's, 'v> {
    ready: &'a mut Option<View<'v>>,
    shop: &'v Shop<'s>,
    jobs: &'a PriceQueue<GrayImage, &'static str>,
    cells: Vec<Cell>,
    closed: bool,
    slot: Slot,
}
impl Picker<'_, '_, '_> {
    fn close(&mut self, confirm: bool) -> Result {
        self.closed = true;
        self.shop.click(if confirm { 753 } else { 521 }, 544)?;

        *self.ready = Some(
            self.shop
                .until(|f| !f.picker() && f.marked(self.slot), "未返回料理详情")?,
        );
        Ok(())
    }
}
impl ServingPicker for Picker<'_, '_, '_> {
    type Reading = PriceRead<&'static str>;
    type Error = &'static str;
    fn queue(&mut self, page: ServingPage) -> Result<Self::Reading> {
        let mut next = None;
        self.shop.until(
            |f| {
                // Once Unity hit-tests the dialog, Cancel gains an orange outline.
                // Price rows alone can look aligned before the first wheel is accepted.
                if page.offset == 0
                    && patch(f.pixels(), [469, 505, 108, 18])
                        .filter(|&[b, _, r]| r > 215 && b < 100)
                        .nth(100)
                        .is_none()
                {
                    return false;
                }
                let Some(cells) = f.cells(page.visible()) else {
                    return false;
                };
                let top = cells[0].y;
                let bottom = cells[cells.len() - 1].y;
                let aligned = if page.offset == 0 {
                    if page.more() {
                        (293..=294).contains(&top) && (399..=400).contains(&bottom)
                    } else {
                        (299..=302).contains(&top)
                    }
                } else if !page.more() {
                    (433..=437).contains(&bottom)
                } else {
                    let dy = top.saturating_sub(self.cells[0].y);
                    let delta = bottom.saturating_sub(self.cells[13].y);
                    (1..=4).contains(&dy) && (1..=4).contains(&delta) && dy + delta >= 3
                };
                if aligned {
                    next = Some(cells)
                }
                aligned
            },
            "逐份列表未对齐",
        )?;
        self.cells = next.ok_or("未找到价格行")?;
        self.jobs.submit(
            self.cells
                .iter_mut()
                .map(|c| std::mem::take(&mut c.price))
                .collect(),
        )
    }
    fn marks(&mut self, _: &[bool], wanted: &[bool]) -> Result {
        let mut frame = self.shop.capture()?;
        for (c, &on) in self.cells.iter().zip(wanted) {
            if !frame.picker() {
                return Err("逐份窗口已关闭");
            }
            if frame.checked(c) != on {
                self.shop.click(c.x, c.y - 49)?;
                frame = self
                    .shop
                    .until(|f| f.picker() && f.checked(c) == on, "未能确认勾选")?;
            }
        }
        if !self
            .cells
            .iter()
            .zip(wanted)
            .all(|(c, &v)| frame.checked(c) == v)
        {
            return Err("逐份勾选不符");
        }
        Ok(())
    }
    fn advance(&mut self, _: ServingPage) -> Result {
        self.shop.wheel(641, 329, -3)
    }
    fn dismiss(&mut self) -> Result {
        self.close(false)
    }
    fn collect(&mut self, prices: Self::Reading) -> Result<Vec<u32>> {
        prices.finish()
    }
    fn invalid(reason: &'static str) -> Self::Error {
        reason
    }
}
impl Shop<'_> {
    pub(super) fn pick<'v>(
        &'v self,
        slot: Slot,
        count: usize,
        total: u64,
        target: Option<&Target>,
        ready: &mut Option<View<'v>>,
    ) -> Result<Vec<u32>> {
        self.click(829, 531)?;
        self.until(|f| f.picker(), "未打开逐份窗口")?;
        self.hover(521, 544)?;
        let mut reader = self.reader.borrow_mut();
        let reader = &mut *reader;
        with_price_queue(
            |prices: &[GrayImage]| {
                let mut output = Vec::with_capacity(prices.len());
                for row in prices.chunks(7) {
                    if row.len() > 1 {
                        if let Some(values) = read_numbers(reader, row, false) {
                            output.extend(values);
                            continue;
                        }
                    }
                    for patch in row {
                        output.push(
                            reader
                                .line(patch)
                                .and_then(|s| detail::number(&s))
                                .ok_or("未能识别单价")?,
                        );
                    }
                }
                Ok(output)
            },
            |jobs| {
                let mut picker = Picker {
                    shop: self,
                    ready,
                    jobs,
                    cells: vec![],
                    closed: false,
                    slot,
                };
                let none = BTreeSet::new();
                let keep = target.map_or(&none, |t| &t.keep);
                let old = target.map(|t| t.dish.prices.as_slice());
                let result = scan_servings(&mut picker, Paging::Whole, count, total, keep, old);
                if !picker.closed && self.capture()?.picker() {
                    picker.close(result.is_ok() && !keep.is_empty())?;
                }
                result
            },
        )
    }
}
