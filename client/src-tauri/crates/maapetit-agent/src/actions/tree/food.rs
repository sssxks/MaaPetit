use super::super::{assist, color_template::Pixels, template::hsv, vision::Frame};
use super::glyph::Glyph;
use super::{
    desktop::{contains, Desktop},
    Host, Result, Stop,
};
use image::{
    imageops::{resize, FilterType},
    GrayImage, Luma,
};
use imageproc::region_labelling::{connected_components, Connectivity};
use std::path::Path;

pub(in crate::actions) struct Food {
    keys: Vec<Glyph>,
    pub(in crate::actions) zero: GrayImage,
    empty: Vec<GrayImage>,
}

#[derive(PartialEq, Eq, Copy, Clone)]
enum State {
    Ready,
    Empty,
    Recovered,
}

pub(super) fn gray([b, g, r]: [u8; 3]) -> u8 {
    ((u32::from(b) * 1868 + u32::from(g) * 9617 + u32::from(r) * 4899 + 8192) >> 14) as u8
}

pub(super) fn correlation(a: &[u8], b: &[u8]) -> f64 {
    let (mut x, mut y, mut xx, mut yy, mut xy) = (0., 0., 0., 0., 0.);
    for (&p, &q) in a.iter().zip(b) {
        let (p, q) = (f64::from(p), f64::from(q));
        x += p;
        y += q;
        xx += p * p;
        yy += q * q;
        xy += p * q;
    }
    let n = a.len() as f64;
    (n * xy - x * y) / ((n * xx - x * x) * (n * yy - y * y)).sqrt()
}

impl Food {
    pub(in crate::actions) fn load(root: &Path) -> Option<Self> {
        let key = image::open(root.join("food_z_key.png")).ok()?.into_rgba8();
        let empty = image::open(root.join("food_empty.png")).ok()?.into_luma8();
        let zero = image::open(root.join("food_zero_mask.png"))
            .ok()?
            .into_luma8();
        let (mut l, mut t, mut r, mut b) = (zero.width(), zero.height(), 0, 0);
        for (x, y, p) in zero.enumerate_pixels() {
            if p[0] > 0 {
                l = l.min(x);
                t = t.min(y);
                r = r.max(x);
                b = b.max(y);
            }
        }
        if l > r || t > b {
            return None;
        }
        let zero = image::imageops::crop_imm(&zero, l, t, r - l + 1, b - t + 1).to_image();
        let mut keys = vec![];
        let mut slots = vec![];
        for s in [1., 0.9, 1.06] {
            let height = |h: u32| (f64::from(h) * s).round_ties_even() as u32;
            keys.push(Glyph::new(&resize(
                &key,
                key.width(),
                height(key.height()),
                FilterType::Triangle,
            ))?);
            slots.push(resize(
                &empty,
                empty.width(),
                height(empty.height()),
                FilterType::Triangle,
            ));
        }
        Some(Self {
            keys,
            zero,
            empty: slots,
        })
    }
    pub(in crate::actions) fn key(&self, p: &Pixels) -> Option<(usize, usize)> {
        self.keys
            .iter()
            .find_map(|tpl| tpl.center(p, [1048, 575, 110, 87], 0.78, 0.80))
            .map(|(x, y)| (x as usize, y as usize))
    }
    pub(in crate::actions) fn hungry(&self, p: &Pixels, (x, y): (usize, usize)) -> bool {
        let mut count = 0;
        let mask = GrayImage::from_fn(48, 39, |i, j| {
            let [b, g, r] = p[(y - 51 + j as usize) * 1280 + x - 87 + i as usize].map(i32::from);
            let [h, s, v] = hsv(r, g, b);
            let on = (4..=22).contains(&h) && s >= 135 && v >= 135;
            count += usize::from(on);
            Luma([u8::from(on)])
        });
        if count < 45 {
            return false;
        }
        let labels = connected_components(&mask, Connectivity::Eight, Luma([0]));
        let mut boxes = vec![[48, 39, 0, 0, 0]; count + 1];
        for (x, y, l) in labels.enumerate_pixels() {
            let [left, top, right, bottom, n] = &mut boxes[l[0] as usize];
            *left = (*left).min(x);
            *top = (*top).min(y);
            *right = (*right).max(x);
            *bottom = (*bottom).max(y);
            *n += 1;
        }
        for (id, [x, y, right, bottom, n]) in boxes.into_iter().enumerate().skip(1) {
            if !(45..=135).contains(&n) {
                continue;
            }
            let (w, h) = (right - x + 1, bottom - y + 1);
            if !(7..=16).contains(&w) || !(11..=21).contains(&h) {
                continue;
            }
            let mut others = 0;
            for row in y..=bottom {
                for col in (x.saturating_sub(7)..x).chain(right + 1..(right + 8).min(48)) {
                    others += u32::from(mask[(col, row)][0]);
                }
            }
            if others > 8 {
                continue;
            }
            let glyph = GrayImage::from_fn(w, h, |i, j| {
                Luma([u8::from(labels[(x + i, y + j)][0] as usize == id) * 255])
            });
            let mut hole = 0;
            for row in h / 3..2 * h / 3 {
                for col in w / 3..2 * w / 3 {
                    hole += u32::from(glyph[(col, row)][0] != 0)
                }
            }
            if hole * 100 > 35 * (2 * w / 3 - w / 3) * (2 * h / 3 - h / 3) {
                continue;
            }
            let norm = resize(
                &glyph,
                self.zero.width(),
                self.zero.height(),
                FilterType::Triangle,
            );
            if correlation(&norm, &self.zero) >= 0.76 {
                return true;
            }
        }
        false
    }
    pub(in crate::actions) fn empty(&self, p: &Pixels, (x, y): (usize, usize)) -> bool {
        let patch = GrayImage::from_fn(66, 50, |i, j| {
            Luma([gray(p[(y - 54 + j as usize) * 1280 + x - 33 + i as usize])])
        });
        self.empty.iter().any(|tpl| {
            // Mean-subtract both patches, including the changing slot background.
            let mut reference = Vec::with_capacity(tpl.len());
            for row in 0..=50 - tpl.height() {
                for col in 0..=66 - tpl.width() {
                    reference.clear();
                    for j in row..row + tpl.height() {
                        let i = (j * 66 + col) as usize;
                        reference.extend_from_slice(&patch.as_raw()[i..i + tpl.width() as usize]);
                    }
                    if correlation(&reference, tpl) >= 0.78 {
                        return true;
                    }
                }
            }
            false
        })
    }
    fn toast(f: &Frame<'_>) -> bool {
        contains(
            f,
            [260, 110, 760, 250],
            &[
                "没有力气时无法使用工具",
                "out of strength",
                "スタミナがないときは道具が使えません",
                "スタミナがない時は道具が使えません",
            ],
        )
    }
    pub(super) fn low(&self, f: &Frame<'_>, check_zero: bool) -> bool {
        let p = f.bgr().as_chunks::<3>().0;
        (check_zero && self.key(p).is_some_and(|key| self.hungry(p, key))) || Self::toast(f)
    }
}

impl<'a> Desktop<'a> {
    pub(super) fn ensure_food(
        &self,
        mut f: Frame<'a>,
        enabled: bool,
        attempt: Option<u32>,
    ) -> Result<(Frame<'a>, u32)> {
        self.check()?;
        let p = f.bgr().as_chunks::<3>().0;
        let zero = self.food.key(p).is_some_and(|key| self.food.hungry(p, key));
        if attempt.is_none() && (self.now() < self.grace.get() || !zero) {
            return Ok((f, 0));
        }
        if !enabled {
            self.log("未开启自动吃食物，自动砍树安全停止。");
            return Err(Stop::NoStamina);
        }
        if attempt.is_some_and(|n| n >= 2) {
            self.log("体力恢复尝试次数已达上限，自动砍树安全停止。");
            return Err(Stop::Blocked);
        }
        for i in 1..=2 {
            let mut previous = None;
            let deadline = self.now() + 5.2;
            loop {
                self.check()?;
                if self.now() >= deadline {
                    self.log("进食前置检测超时，自动砍树安全停止。");
                    return Err(Stop::Blocked);
                }
                let p = f.bgr().as_chunks::<3>().0;
                let state = self
                    .food
                    .key(p)
                    .filter(|_| self.idle(&f) && assist::clear_hud(&f))
                    .map(|k| {
                        if zero && !self.food.hungry(p, k) && !Food::toast(&f) {
                            State::Recovered
                        } else if self.food.empty(p, k) {
                            State::Empty
                        } else {
                            State::Ready
                        }
                    });
                if state == previous {
                    match state {
                        Some(State::Empty) => {
                            self.log("快捷栏未配置食物，自动砍树安全停止。");
                            return Err(Stop::NoStamina);
                        }
                        Some(State::Recovered) => {
                            self.grace.set(self.now() + 5.);
                            return Ok((f, 0));
                        }
                        Some(State::Ready) => break,
                        None => {}
                    }
                }
                previous = state;
                self.wait(if state.is_some() { 0.35 } else { 0.20 })?;
                f = self.capture().ok_or(Stop::MissingFrame)?;
            }
            self.hold("food", 0.)?;
            self.log(&format!("已发送第 {i} 次进食按键，等待体力恢复。"));
            let start = self.now();
            let mut animation = false;
            while self.now() - start < 4.2 {
                self.wait((4.2 - (self.now() - start)).clamp(0., 0.45))?;
                f = self.capture().ok_or(Stop::MissingFrame)?;
                let p = f.bgr().as_chunks::<3>().0;
                let key = self.food.key(p);
                if key.is_none() && !self.idle(&f) {
                    animation = true;
                    continue;
                }
                if !key.is_some_and(|k| self.food.hungry(p, k))
                    && (key.is_some() || animation)
                    && !Food::toast(&f)
                    && (attempt.is_none() || animation || self.now() - start >= 0.9)
                {
                    self.grace.set(self.now() + 5.);
                    self.log("已自动按 Z 补充食物。");
                    return Ok((f, 1));
                }
            }
        }
        self.log("进食后未能确认体力恢复，自动砍树安全停止。");
        Err(Stop::Blocked)
    }
}
