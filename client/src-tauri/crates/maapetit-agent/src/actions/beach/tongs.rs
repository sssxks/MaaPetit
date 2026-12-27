use super::super::{
    assist::regions::regions,
    color_template::Template,
    cv::{Cv, AREA, LINEAR, NEAREST},
};
use super::Point;
use image::{GrayImage, Luma, RgbaImage};
use petit_hud::bgr_to_hsv;
use std::path::Path;

type Roi = [usize; 4];
pub(super) fn hsv(bgr: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (1280 * y + x) * 3;
    bgr_to_hsv([bgr[i], bgr[i + 1], bgr[i + 2]])
}
fn pixels(bgr: &[u8], [x, y, w, h]: Roi) -> impl Iterator<Item = [u8; 3]> + '_ {
    (y..y + h).flat_map(move |j| (x..x + w).map(move |i| hsv(bgr, i, j)))
}

pub(super) struct Prompt(Vec<Template>);
impl Prompt {
    pub fn load(cv: &Cv, root: &Path) -> Option<Self> {
        let raw = image::open(root.join("exploration/tongs_catch_icon.png"))
            .ok()?
            .into_rgba8();
        let (w, h) = (raw.width() as usize, raw.height() as usize);
        let rgb: Vec<_> = raw.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let alpha: Vec<_> = raw.pixels().map(|p| p[3]).collect();
        let mut templates = Vec::new();
        for factor in [1., 0.90, 1.10, 0.82, 1.18] {
            let [sw, sh] = [w, h].map(|v| (v as f64 * factor).round_ties_even().max(16.) as usize);
            let colors = cv.resize(&rgb, w, 3, (sw, sh), if factor < 1. { AREA } else { 2 });
            let mask = cv.resize(&alpha, w, 1, (sw, sh), NEAREST);
            let scaled = RgbaImage::from_fn(sw as u32, sh as u32, |x, y| {
                let i = y as usize * sw + x as usize;
                image::Rgba([colors[3 * i], colors[3 * i + 1], colors[3 * i + 2], mask[i]])
            });
            templates.push(Template::from_image(&scaled)?);
        }
        Some(Self(templates))
    }
    pub fn detect(&self, bgr: &[u8], fast: bool, single: bool) -> Option<Point> {
        let [x, y, w, h] = if fast {
            [430, 140, 420, 310]
        } else {
            [240, 100, 800, 460]
        };
        let mut n = 0;
        let mask = GrayImage::from_fn((w / 2) as u32, (h / 2) as u32, |i, j| {
            let [h, s, v] = hsv(bgr, x + i as usize * 2, y + j as usize * 2);
            let yellow = (18..=35).contains(&h) && s >= 110 && v >= 160;
            n += usize::from(yellow);
            Luma([yellow as u8])
        });
        if n < 55 {
            return None;
        }
        let mut found = None;
        for r in regions(&mask) {
            let (a, b) = (r.max_x - r.min_x + 1, r.max_y - r.min_y + 1);
            if !(55..=1350).contains(&r.count)
                || !(10..=48).contains(&a)
                || !(10..=50).contains(&b)
                || !(60 * b..=145 * b).contains(&(100 * a))
            {
                continue;
            }
            let l = x + (r.min_x as usize * 2).saturating_sub(12);
            let t = y + (r.min_y as usize * 2).saturating_sub(12);
            let right = x + w.min(2 * r.max_x as usize + 14);
            let bottom = y + h.min(2 * r.max_y as usize + 14);
            if self
                .0
                .iter()
                .take(if fast { 3 } else { 5 })
                .any(|p| p.correlates(bgr.as_chunks::<3>().0, [l, t, right - l, bottom - t], 0.82))
            {
                if found.is_some() {
                    return None;
                }
                found = Some(((l + right) as f64 / 2., (t + bottom) as f64 / 2.));
                if !single {
                    break;
                }
            }
        }
        found
    }
}

struct Glyph {
    width: usize,
    mask: Vec<u8>,
}
fn load(cv: &Cv, path: &Path, scales: &[f64], binary: bool) -> Vec<Glyph> {
    let Ok(img) = image::open(path) else {
        return vec![];
    };
    let mut gray = img.into_luma8();
    if binary {
        for p in gray.as_mut() {
            *p = if *p >= 128 { 255 } else { 0 }
        }
    }
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    scales
        .iter()
        .map(|s| {
            let [width, height] = [w, h].map(|n| (n as f64 * s).round_ties_even().max(8.) as usize);
            Glyph {
                width,
                mask: cv.resize(
                    &gray,
                    w,
                    1,
                    (width, height),
                    if binary {
                        NEAREST
                    } else if *s < 1. {
                        AREA
                    } else {
                        LINEAR
                    },
                ),
            }
        })
        .collect()
}
fn best(cv: &Cv, mask: &[u8], w: usize, templates: &[Glyph]) -> (f64, i32, i32) {
    let mut out = (-1., 0, 0);
    for t in templates {
        let h = t.mask.len() / t.width;
        if t.width > w || h > mask.len() / w {
            continue;
        }
        let (score, x, y) = cv.best(mask, w, &t.mask, t.width, 1);
        if score > out.0 {
            out = (score, (x + t.width / 2) as i32, (y + h / 2) as i32);
        }
    }
    out
}

// OpenCV's ellipse is a stack of inclusive horizontal runs.
fn morph<const DILATE: bool>(m: &[u8], w: usize, r: usize) -> Vec<u8> {
    let h = m.len() / w;
    let mut out = vec![if DILATE { 0 } else { 255 }; m.len()];
    for j in 0..=2 * r {
        let span = ((r * r - j.abs_diff(r).pow(2)) as f64)
            .sqrt()
            .round_ties_even() as usize;
        for y in r.saturating_sub(j)..h - (j.saturating_sub(r)) {
            let row = &m[(y + j - r) * w..][..w];
            let dst = &mut out[y * w..][..w];
            for k in 0..=2 * span {
                let a = k.saturating_sub(span);
                let b = span.saturating_sub(k);
                for (v, &p) in dst[b..].iter_mut().zip(&row[a..]) {
                    *v = if DILATE { (*v).max(p) } else { (*v).min(p) };
                }
            }
        }
    }
    out
}

pub(super) struct Tools {
    action: Vec<Glyph>,
    wheel: Vec<Glyph>,
    rod: Vec<Glyph>,
}
impl Tools {
    pub fn load(cv: &Cv, root: &Path) -> Self {
        let scales = [0.92, 1., 1.08];
        Self {
            action: load(
                cv,
                &root.join("exploration/tongs_action_icon.png"),
                &scales,
                true,
            ),
            wheel: load(
                cv,
                &root.join("exploration/wheel_tongs_icon.png"),
                &scales,
                true,
            ),
            rod: load(
                cv,
                &root.join("fishing/wheel_rod_icon.png"),
                &[1.05, 1., 0.95, 0.9, 0.85],
                false,
            ),
        }
    }
    pub fn ready(&self) -> bool {
        !self.action.is_empty()
    }
    fn score(&self, cv: &Cv, bgr: &[u8], min: u8) -> f64 {
        let colors: Vec<_> = pixels(bgr, [1104, 598, 108, 114]).collect();
        let check = |value: u8, sat: u8, background: Option<&[u8]>| {
            let mut count = 0;
            let mask: Vec<_> = colors
                .iter()
                .enumerate()
                .map(|(i, &[_, s, v])| {
                    if v >= value
                        && s <= sat
                        && background.is_none_or(|bg| v.saturating_sub(bg[i]) >= 12)
                    {
                        count += 1;
                        255
                    } else {
                        0
                    }
                })
                .collect();
            (
                if count < 80 {
                    0.
                } else {
                    best(cv, &mask, 108, &self.action).0
                },
                count,
            )
        };
        let (mut score, n) = check(min, 60, None);
        if score < 0.62 && n as f64 >= 0.14 * 108. * 114. {
            score = score.max(check((min + 30).max(225), 55, None).0);
            if score < 0.62 {
                let v: Vec<_> = colors.iter().map(|p| p[2]).collect();
                let bg = morph::<true>(&morph::<false>(&v, 108, 4), 108, 4);
                score = score.max(check(min, 65, Some(&bg)).0);
            }
        }
        score
    }
    pub fn equipped(&self, cv: &Cv, bgr: &[u8], tab: impl FnOnce() -> bool) -> bool {
        self.score(cv, bgr, 195) >= 0.62 || (tab() && self.score(cv, bgr, 170) >= 0.80)
    }
    pub fn wheel(&self, cv: &Cv, bgr: &[u8]) -> (Option<(i32, i32)>, bool) {
        let v: Vec<_> = pixels(bgr, [390, 115, 500, 485]).map(|p| p[2]).collect();
        let mut mask = morph::<true>(&v, 500, 7);
        let mut count = 0;
        for (m, p) in mask.iter_mut().zip(v) {
            *m = if *m >= 170 && p < 135 {
                count += 1;
                255
            } else {
                0
            };
        }
        if count < 120 {
            return (None, false);
        }
        let (score, x, y) = best(cv, &mask, 500, &self.wheel);
        let slot = (score >= 0.56).then_some((390 + x, 115 + y));
        (
            slot,
            slot.is_some() || best(cv, &mask, 500, &self.rod).0 >= 0.62,
        )
    }
}
pub(super) fn highlighted(bgr: &[u8], (x, y): (i32, i32)) -> bool {
    pixels(bgr, [x as usize - 48, y as usize - 48, 96, 96])
        .filter(|&[h, s, v]| (14..=36).contains(&h) && s >= 95 && v >= 185)
        .count()
        >= 900
}
