use super::{super::cv::Cv, associate::crop};
use petit_hud::bgr_to_hsv;
fn still(cv: &Cv, a: &[u8], b: &[u8], left: usize, width: usize) -> Option<bool> {
    let w = if width == 920 { 960 } else { width };
    let h = 450;
    let hann = |n: usize| {
        (0..n)
            .map(|i| (std::f64::consts::PI * i as f64 / (n - 1) as f64).sin() as f32)
            .collect::<Vec<_>>()
    };
    let xs = hann(width);
    let ys = hann(h);
    let spectrum = |f: &[u8]| {
        let gray = cv.gray(&crop(f, left as i32, 130, width as i32, 450), width);
        let mut z = vec![0f32; w * h * 2];
        for (y, &v) in ys.iter().enumerate() {
            for (x, &u) in xs.iter().enumerate() {
                z[(y * w + x) * 2] = gray[y * width + x] as f32 * (u * v)
            }
        }
        cv.complex_dft(&mut z, w, false)?;
        Some(z)
    };
    let mut z = spectrum(a)?;
    let other = spectrum(b)?;
    for (v, q) in z.chunks_exact_mut(2).zip(other.chunks_exact(2)) {
        let re = v[0] * q[0] + v[1] * q[1];
        let im = v[1] * q[0] - v[0] * q[1];
        let norm = (re * re + im * im).sqrt().max(f32::EPSILON);
        v[0] = re / norm;
        v[1] = im / norm;
    }
    cv.complex_dft(&mut z, w, true)?;
    let peak = (0..w * h).max_by(|&i, &j| z[i * 2].total_cmp(&z[j * 2]))?;
    let x = (peak % w + w / 2) % w;
    let y = (peak / w + h / 2) % h;
    if x.abs_diff(w / 2) > 5 || y.abs_diff(h / 2) > 5 {
        return Some(false);
    }
    let (mut sum, mut dx, mut dy) = (0., 0., 0.);
    for row in y - 2..=y + 2 {
        for col in x - 2..=x + 2 {
            let v = z[2 * (((row + h / 2) % h) * w + (col + w / 2) % w)] as f64;
            sum += v;
            dx += v * (col as f64 - w as f64 / 2.);
            dy += v * (row as f64 - h as f64 / 2.);
        }
    }
    Some(sum >= 0.22 && dx.hypot(dy) <= 2.5 * sum)
}
#[derive(Default)]
struct Diff {
    sum: u64,
    n: usize,
}
impl Diff {
    fn add(&mut self, v: u32) {
        self.sum += v as u64;
        self.n += 1
    }
    fn mean(&self) -> f64 {
        self.sum as f64 / (3 * self.n) as f64
    }
}
fn difference(a: &[u8], b: &[u8], i: usize) -> u32 {
    (0..3)
        .map(|c| a[i * 3 + c].abs_diff(b[i * 3 + c]) as u32)
        .sum()
}
pub(super) fn motion(cv: &Cv, a: &[u8], b: &[u8], side: i8, sea: &[u8]) -> f64 {
    let (l, r) = match side {
        -1 => (700, 1180),
        1 => (100, 580),
        _ => (180, 1100),
    };
    let mut all = Diff::default();
    let mut solid = Diff::default();
    let mut land = Diff::default();
    for y in 130..580 {
        for x in l..r {
            let i = y * 1280 + x;
            let v = difference(a, b, i);
            all.add(v);
            if sea[i] == 0 {
                land.add(v)
            }
            if side == 0 && (330..510).contains(&y) && (560..720).contains(&x) {
                continue;
            }
            let [_, s, value] = bgr_to_hsv([b[3 * i], b[3 * i + 1], b[3 * i + 2]]);
            if s <= 105 && (20..=238).contains(&value) {
                solid.add(v)
            }
        }
    }
    if solid.n >= 3000 {
        return solid.mean();
    }
    if all.sum == 0 || still(cv, a, b, l, r - l) == Some(true) {
        return 0.;
    }
    if land.n >= 3000 {
        land.mean()
    } else {
        all.mean()
    }
}
pub(super) fn scenery(a: &[u8], b: &[u8], water: Option<&[u8]>) -> f64 {
    let strip = |l: usize| {
        let mut all = Diff::default();
        let mut land = Diff::default();
        for y in 110..440 {
            for i in y * 1280 + l..y * 1280 + l + 410 {
                let v = difference(a, b, i);
                all.add(v);
                if water.is_some_and(|w| w[i] == 0) {
                    land.add(v)
                }
            }
        }
        if land.n >= 3500 {
            land.mean()
        } else {
            all.mean()
        }
    };
    (strip(50) + strip(820)) * 0.5
}
#[derive(Default)]
pub(super) struct Clock {
    pub since: Option<f64>,
    pub elapsed: f64,
}
impl Clock {
    pub fn observe(&mut self, now: f64, motion: f64) {
        if let Some(t) = self.since.take().filter(|_| motion >= 2.) {
            self.elapsed += (now - t).clamp(0., 0.45)
        }
    }
}
#[cfg(test)]
#[test]
fn survey_counts_motion_once_and_caps_slow_inference() {
    let mut c = Clock::default();
    for (time, v) in [(10., 2.), (11., 1.99), (12., 5.)] {
        c.since = Some(time);
        c.observe(time + 1., v);
        c.observe(time + 2., v)
    }
    assert_eq!(c.elapsed, 0.9)
}

use super::{
    super::claim::Screen,
    desktop::Host,
    landmarks::Landmarks,
    runtime::{Image, Run},
};
pub(super) struct Progress<H: Host> {
    frame: Option<(Image<H>, f64)>,
    features: Option<(Landmarks, f64)>,
    still: u32,
    pinned: u32,
    free: u32,
    pub attempts: u32,
}
impl<H: Host> Progress<H> {
    pub fn new() -> Self {
        Self {
            frame: None,
            features: None,
            still: 0,
            pinned: 0,
            free: 0,
            attempts: 0,
        }
    }
    pub fn reset(&mut self) {
        self.frame = None;
        self.features = None;
        self.still = 0;
        self.pinned = 0
    }
    pub fn stalled(
        &mut self,
        run: &Run<H>,
        f: &Image<H>,
        sea: &[u8],
        now: f64,
        water: Option<&[u8]>,
    ) -> bool {
        if let Some((prev, t)) = &self.frame {
            if now - t < 0.40 {
                return false;
            }
            let score = scenery(prev.pixels(), f.pixels(), water).min(motion(
                &run.cv,
                prev.pixels(),
                f.pixels(),
                run.sea(),
                sea,
            ));
            if score < 2. {
                self.still += 1;
                self.free = 0
            } else {
                self.still = 0;
                if score >= 4.2 {
                    self.free += 1;
                    if self.free >= 8 {
                        self.attempts = 0
                    }
                }
            }
        }
        self.frame = Some((f.clone(), now));
        if self.features.as_ref().is_none_or(|(_, t)| now - t >= 1.8) {
            let current = Landmarks::extract(&run.cv, f.pixels(), sea);
            if let Some((last, _)) = &self.features {
                let matched = last.displacement(&current);
                if matched.is_some_and(|(_, dy)| dy >= 14.) {
                    self.still = 0
                }
                self.pinned = if matched.is_some_and(|(n, dy)| n >= 16 && dy < 14.) {
                    self.pinned + 1
                } else {
                    0
                }
            }
            self.features = Some((current, now));
        }
        self.pinned >= 2 || self.still >= 4
    }
}
