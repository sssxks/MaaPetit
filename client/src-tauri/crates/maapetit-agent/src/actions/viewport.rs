//! Convert the most recent controller image to the 1280×720 action reference.
//! Recognition boxes are in reference space. Only the desktop input boundary
//! maps them back to the measured content rectangle.
use super::{
    cv::{Cv, AREA, LINEAR},
    input::Session,
    vision::Frame,
};

type Point = (i32, i32);
type Roi = [i32; 4];

fn round(x: f64) -> i32 {
    x.round_ties_even() as i32
}

const ASPECT: f64 = 1280. / 720.;
const FULL: f64 = 1.6 / ASPECT;
const TOLERANCE: f64 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View(pub Roi);
pub(super) const REFERENCE: View = View([0, 0, 1280, 720]);

#[derive(Clone, Copy)]
pub(super) enum Anchor {
    Auto,
    Panel,
    Hud,
}

/// A sequence of observations driving the same held keys or mouse button.
/// Refuse a changed crop or resolution until the caller can recalibrate
/// between actions. Reference captures reuse Maa's original frame.
pub(super) struct Display {
    pub view: View,
    width: usize,
    height: usize,
    cv: Cv,
}

impl Display {
    pub fn measure(session: &Session<'_>) -> Option<Self> {
        let first = session.capture()?;
        let (width, height) = (first.width(), first.height());
        let view = View::detect(first.bgr(), width, height)?;
        Some(Self {
            view,
            width,
            height,
            cv: Cv::load()?,
        })
    }

    pub fn capture<'a>(&self, session: &'a Session<'a>) -> Option<Frame<'a>> {
        let frame = session.capture()?;
        if (frame.width(), frame.height()) != (self.width, self.height) {
            return None;
        }
        let view = View::detect(frame.bgr(), self.width, self.height)?;
        if self.view != view {
            return None;
        }
        view.frame(session, &self.cv, frame)
    }
}

struct Raw<'a> {
    data: &'a [u8],
    width: i32,
    height: i32,
}
impl Raw<'_> {
    fn pixel(&self, x: i32, y: i32) -> &[u8] {
        let start = ((y * self.width + x) * 3) as usize;
        &self.data[start..start + 3]
    }
    fn dark(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        let mut bright = 0;
        let mut samples = 0;
        let (mut run, mut longest, mut dark, mut total) = (0, 0, 0, 0);
        for i in (x..x + w).step_by((w / 48).max(1) as usize) {
            let before = bright;
            for j in (y..y + h).step_by((h / 8).max(1) as usize) {
                samples += 1;
                if self.pixel(i, j).iter().any(|&v| v > 16) {
                    bright += 1
                }
            }
            total += 1;
            if before == bright {
                dark += 1;
                run += 1;
                longest = longest.max(run)
            } else {
                run = 0
            }
        }
        samples > 0 && (bright <= samples / 100 || dark * 10 >= total * 7 && longest * 3 >= total)
    }
    fn sides(&self) -> Option<(i32, i32)> {
        let w = self.width;
        let min = round(w as f64 / 160.).max(8);
        let step = (w / 160).max(1);
        let limit = w / 2 - min;
        let mut l = 0;
        while l < limit && self.dark(l, 0, step, self.height) {
            l += step
        }
        if l < min {
            return None;
        }
        l = (l - step).max(0);
        while l < limit && self.dark(l, 0, 1, self.height) {
            l += 1
        }
        let mut r = w;
        while r > w - limit && self.dark(r - step, 0, step, self.height) {
            r -= step
        }
        if w - r < min {
            return None;
        }
        r = (r + step).min(w);
        while r > l && self.dark(r - 1, 0, 1, self.height) {
            r -= 1
        }
        let dev = ((r - l) as f64 / self.height as f64) / ASPECT;
        (r - l >= min * 4 && (dev - 1.).abs().min((dev - FULL).abs()) <= TOLERANCE)
            .then_some((l, r - l))
    }
    fn title(&self, left: i32, w: i32, h: i32) -> bool {
        // Check the two shoulders, excluding window buttons and title text.
        #[derive(Default)]
        struct Stats {
            n: f64,
            sum: [f64; 3],
            sq: [f64; 3],
        }
        impl Stats {
            fn add(&mut self, p: &[u8]) {
                self.n += 1.;
                for (i, &v) in p.iter().enumerate() {
                    self.sum[i] += v as f64;
                    self.sq[i] += (v as f64).powi(2)
                }
            }
            fn deviation(&self) -> f64 {
                (0..3)
                    .map(|i| {
                        (self.sq[i] / self.n - (self.sum[i] / self.n).powi(2))
                            .max(0.)
                            .sqrt()
                    })
                    .sum::<f64>()
                    / 3.
            }
        }
        let mut all = Stats::default();
        let mut rows = 0.;
        for y in 2..h - 2 {
            let mut row = Stats::default();
            for (a, b) in [(0.15, 0.35), (0.65, 0.85)] {
                for x in round(a * w as f64)..round(b * w as f64) {
                    let p = self.pixel(left + x, y);
                    row.add(p);
                    all.add(p)
                }
            }
            rows += row.deviation()
        }
        rows / ((h - 4) as f64) < 8. && all.deviation() < 12.
    }
}

impl View {
    pub fn detect(data: &[u8], width: usize, height: usize) -> Option<Self> {
        if !(64..=4096).contains(&width)
            || !(36..=4096).contains(&height)
            || data.len() != width * height * 3
        {
            return None;
        }
        if (width, height) == (1280, 720) {
            return Some(REFERENCE);
        }
        let raw = Raw {
            data,
            width: width as i32,
            height: height as i32,
        };
        let (x, w) = raw.sides().unwrap_or((0, raw.width));
        let h = raw.height;
        let aspect = w as f64 / h as f64;
        let dev = aspect / ASPECT;
        let inner = round(w as f64 * 9. / 16.);
        let extra = h - inner;
        if (0.945..=0.985).contains(&dev)
            && (8..=round(h as f64 * 0.08)).contains(&extra)
            && raw.title(x, w, extra)
        {
            return Some(Self([x, extra, w, inner]));
        }
        if (dev - FULL).abs() <= TOLERANCE {
            let top = extra / 2;
            let bottom = top + inner;
            if top >= 2
                && bottom + 1 < h
                && raw.dark(x, 0, w, top - 1)
                && raw.dark(x, bottom + 1, w, h - bottom - 1)
            {
                return Some(Self([x, top, w, inner]));
            }
        } else if (dev - 1.).abs() > TOLERANCE && !(1.95..=2.62).contains(&aspect) {
            return None;
        }
        Some(Self([x, 0, w, h]))
    }
    pub fn frame<'a>(self, session: &'a Session<'a>, cv: &Cv, raw: Frame<'a>) -> Option<Frame<'a>> {
        if self == REFERENCE && (raw.width(), raw.height()) == (1280, 720) {
            return Some(raw);
        }
        let bytes = self.normalize(cv, raw.bgr(), raw.width());
        session.frame_bgr(&bytes, 1280, 720)
    }

    pub fn normalize(self, cv: &Cv, data: &[u8], width: usize) -> Vec<u8> {
        let [x, y, w, h] = self.0.map(|v| v as usize);
        let mut crop = Vec::with_capacity(w * h * 3);
        for row in data.chunks_exact(width * 3).skip(y).take(h) {
            crop.extend_from_slice(&row[3 * x..3 * (x + w)])
        }
        if (w, h) == (1280, 720) {
            return crop;
        }
        cv.resize(
            &crop,
            w,
            3,
            (1280, 720),
            if w >= 1280 && h >= 720 { AREA } else { LINEAR },
        )
    }
    pub fn input(self, (x, y): Point) -> Point {
        let [l, t, w, h] = self.0;
        (
            l + round((x * w) as f64 / 1280.).clamp(0, w - 1),
            t + round((y * h) as f64 / 720.).clamp(0, h - 1),
        )
    }
    fn aspect(self) -> f64 {
        (self.0[2] as f64 / self.0[3] as f64) / ASPECT
    }
    pub fn vertical(self) -> f64 {
        self.aspect().min(1.)
    }
    pub fn horizontal(self) -> f64 {
        (1. / self.aspect()).min(1.)
    }
    pub fn panel_x(self, x: i32) -> i32 {
        let sx = self.horizontal();
        if sx >= 0.999 {
            x
        } else {
            round(640. + (x - 640) as f64 * sx)
        }
    }
    pub fn panel_y(self, y: i32) -> i32 {
        round(360. + (y - 360) as f64 * self.vertical())
    }
    pub fn band(self, [x, y, w, h]: Roi) -> Roi {
        let px = |i| round(640. + (i - 640) as f64 * self.horizontal());
        let l = px(x);
        let t = self.panel_y(y);
        [l, t, px(x + w) - l, self.panel_y(y + h) - t]
    }
    pub fn search(self, roi: Roi, anchor: Anchor) -> Roi {
        let sx = self.horizontal();
        if sx >= 0.999 {
            return roi;
        }
        let hud = |i: i32| {
            if i < 640 {
                round(i as f64 * sx)
            } else {
                round(1280. - (1280 - i) as f64 * sx)
            }
        };
        let [x, y, w, h] = roi;
        let r = x + w;
        let (left, right) = match anchor {
            Anchor::Panel => (self.panel_x(x), self.panel_x(r)),
            Anchor::Hud => (hud(x), hud(r)),
            Anchor::Auto => (
                x.min(self.panel_x(x)).min(hud(x)).max(0),
                r.max(self.panel_x(r)).max(hud(r)).min(1280),
            ),
        };
        [left, y, (right - left).max(1), h]
    }
    pub fn ocr_width(self) -> i32 {
        round(1280. * (1. / self.horizontal()))
    }
    pub fn expand(self, [x, y, w, h]: Roi) -> Roi {
        let factor = 1. / self.horizontal();
        let width = self.ocr_width();
        let l = round(x as f64 * factor).clamp(0, width - 1);
        [l, y, round(w as f64 * factor).clamp(1, width - l), h]
    }
    pub fn restore(self, [x, y, w, h]: Roi) -> Roi {
        let sx = self.horizontal();
        [round(x as f64 * sx), y, round(w as f64 * sx).max(1), h]
    }
}

#[cfg(test)]
#[test]
fn letterbox_widescreen_and_unsupported_capture() {
    let mut data = vec![110; 1152 * 720 * 3];
    assert_eq!(
        View::detect(&data, 1152, 720),
        Some(View([0, 0, 1152, 720]))
    );
    data[..1152 * 36 * 3].fill(0);
    data[1152 * 684 * 3..].fill(0);
    let v = View::detect(&data, 1152, 720).unwrap();
    assert_eq!(v.input((640, 0)), (576, 36));
    assert_eq!(v.input((640, 360)), (576, 360));
    let wide = View::detect(&vec![90; 1680 * 720 * 3], 1680, 720).unwrap();
    assert_eq!(wide.input((640, 360)), (840, 360));
    assert_eq!(wide.ocr_width(), 1680);
    assert!(View::detect(&vec![90; 2560 * 720 * 3], 2560, 720).is_none());
}
