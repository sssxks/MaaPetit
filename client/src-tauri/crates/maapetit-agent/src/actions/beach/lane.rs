use super::super::cv::{Cv, NEAREST};
use super::{
    desktop::{Host, Result},
    motion::Walk,
    runtime::{Image, Run},
    species::Lock,
    terrain::coverage,
    Detection, Point,
};
use image::{GrayImage, Luma};
use imageproc::region_labelling::{connected_components, Connectivity};

pub(super) fn part(m: &[u8], area: [usize; 4], test: impl Fn(u8) -> bool) -> f64 {
    coverage(m, 320, area, test)
}
pub(super) fn valid(i: usize) -> bool {
    let (x, y) = (i % 320, i / 320);
    (54..186).contains(&y) && !(y >= 138 && x >= 266) && !(y >= 156 && x < 56)
}
pub(super) fn ocean(cv: &Cv, m: &[u8], mask: Option<&[u8]>) -> Vec<u8> {
    let Some(mask) = mask else {
        return vec![0; 320 * 192];
    };
    let mut grid = cv.resize(mask, 1280, 1, (320, 192), NEAREST);
    for (i, p) in grid.iter_mut().enumerate() {
        if !valid(i) {
            *p = 0;
        }
    }
    let labels = connected_components(
        &GrayImage::from_raw(320, 192, grid).unwrap(),
        Connectivity::Eight,
        Luma([0]),
    );
    let mut counts = vec![(0usize, 0usize)];
    for (&id, &v) in labels.iter().zip(m) {
        let i = id as usize;
        if i >= counts.len() {
            counts.resize(i + 1, (0, 0));
        }
        counts[i].0 += 1;
        counts[i].1 += usize::from(v == 0);
    }
    labels
        .iter()
        .enumerate()
        .map(|(idx, &id)| {
            let (n, other) = counts[id as usize];
            u8::from(id > 0 && n >= 80 && 4 * other < n && m[idx] != 0)
        })
        .collect()
}
pub(super) fn seagrass(m: &[u8]) -> bool {
    part(m, [64, 82, 256, 180], |v| v == 3) * 18816. < 420.
        && part(m, [90, 84, 140, 115], |v| v == 1) >= 0.55
        && part(m, [180, 84, 230, 115], |v| v == 1) >= 0.55
        && part(m, [112, 134, 208, 168], |v| v == 2) >= 0.35
}
pub(super) fn feet(m: &[u8]) -> bool {
    part(m, [119, 133, 201, 157], |v| v >= 2) >= 0.35 && !seagrass(m)
}
pub(super) fn forward(m: &[u8], sea: &[u8]) -> bool {
    let (mut other, mut deep, mut good) = (0, 0, 0);
    for y in 80..136 {
        for x in (110..140).chain(180..210) {
            let i = y * 320 + x;
            let water = m[i] == 1 || sea[i] != 0;
            deep += i32::from(water);
            other += i32::from(m[i] == 0);
            good += i32::from(!water && m[i] >= 2);
        }
    }
    other < 2016 && deep < 1512 && good >= 1176
}
pub(super) fn clear(m: &[u8], sea: &[u8], keys: Walk) -> bool {
    feet(m)
        && (keys.forward <= 0 || forward(m, sea))
        && (keys.forward >= 0 || part(m, [132, 150, 188, 178], |v| v >= 2) >= 0.5)
        && (keys.side == 0
            || part(
                m,
                if keys.side < 0 {
                    [90, 116, 136, 154]
                } else {
                    [184, 116, 230, 154]
                },
                |v| v >= 2,
            ) >= 0.5)
}
pub(super) fn deflect(
    reefs: &[Detection],
    feet: f64,
    preferred: f64,
    target: Option<Point>,
) -> f64 {
    let mut total = 0.;
    for d in reefs {
        let [l, t, r, b] = d.rect;
        if b < 275. || t > feet + 60. {
            continue;
        }
        if let Some((x, y)) = target {
            let f = ((feet - feet.min(b)) / (feet - y).max(1.)).clamp(0., 1.);
            let u = 640. + (x - 640.) * f;
            if b <= y + 12. || u < l - 58. || u > r + 58. {
                continue;
            }
        }
        let dx = (l + r) * 0.5 - 640.;
        let clearance = dx.abs() - ((r - l) * 0.5).max(20.) - 92.;
        let weight = ((b - 275.) / (feet - 275.).max(1.)).clamp(0.2, 1.);
        let dir = if dx.abs() >= 24. {
            -dx.signum()
        } else if preferred > 0. {
            1.
        } else {
            -1.
        };
        total += dir
            * if target.is_some() { 26. } else { 38. }
            * weight
            * ((120. - clearance) / 120.).clamp(0., 1.);
    }
    let cap = if target.is_some() { 26. } else { 40. };
    total.clamp(-cap, cap)
}

#[derive(Default)]
pub(super) struct Return {
    pub wet: u8,
    pub dry: u8,
    pub returning: bool,
    pub after: bool,
    pub align: u32,
    pub turns: u32,
    pub started: Option<f64>,
}
impl Return {
    pub fn pending(&self) -> bool {
        self.after || self.returning || self.align > 0
    }
    pub fn finish(&mut self) {
        self.after = !self.returning;
        self.wet = 0;
        self.dry = 0;
    }
    pub fn observe(&mut self, m: &[u8], y: usize) {
        if !(14..=178).contains(&y) {
            self.wet = 0;
            self.dry = 0;
            return;
        }
        let area = [128, y - 14, 192, y + 14];
        let wet = part(m, area, |v| v == 2) > 0.55;
        let dry = part(m, area, |v| v == 3) > 0.6
            || (part(m, area, |v| matches!(v, 1 | 2)) < 0.2
                && [110, 185]
                    .into_iter()
                    .all(|x| part(m, [x, y - 14, x + 25, y + 14], |v| v == 3) > 0.6));
        self.wet = if wet { (self.wet + 1).min(3) } else { 0 };
        self.dry = if dry { (self.dry + 1).min(3) } else { 0 };
        if self.wet == 3 {
            self.returning = true;
            self.after = false;
            self.align = 0
        } else if self.dry == 3 {
            self.returning = false;
            self.after = false;
            self.turns = 0;
            self.started = None;
        }
    }
}
impl<H: Host> Run<H> {
    pub fn ground(&mut self, f: &Image<H>, y: f64) -> Result {
        self.segment(f)?;
        if !self.opts.contour && !self.sand.returning {
            self.sand.observe(
                self.terrain.ground.as_ref().unwrap(),
                (y * 192. / 720.).round_ties_even() as usize,
            );
        }
        Ok(())
    }
    pub fn deep_path(&self, (x, y): Point) -> bool {
        let (tx, ty) = (
            (x * 0.25).clamp(0., 319.),
            (y * (192. / 720.)).clamp(0., 191.),
        );
        if ty >= 136. {
            return false;
        }
        let m = self.terrain.ground.as_deref().unwrap();
        let coast = self
            .terrain
            .ocean
            .as_ref()
            .map(|v| ocean(&self.cv, m, Some(v)));
        let mut hits = 0;
        for f in [0.3, 0.5, 0.7, 0.9, 1.] {
            let x = (160. + (tx - 160.) * f).round_ties_even() as usize;
            let y = (142. + (ty - 142.) * f).round_ties_even() as usize;
            let area = [
                x.saturating_sub(2),
                y.saturating_sub(2),
                (x + 3).min(320),
                (y + 3).min(192),
            ];
            let [l, t, r, b] = area;
            let mut deep = 0;
            for j in t..b {
                for i in l..r {
                    if m[j * 320 + i] == 1
                        && !self.terrain.reefs.iter().any(|d| {
                            let [a, b, c, e] = d.rect;
                            let (u, v) = (i as f64, j as f64);
                            u >= (a / 4.).round_ties_even() - 4.
                                && u < (c / 4.).round_ties_even() + 4.
                                && v >= (b * (192. / 720.)).round_ties_even() - 4.
                                && v < (e * (192. / 720.)).round_ties_even() + 4.
                        })
                    {
                        deep += 1
                    }
                }
            }
            let raw = deep as f64 / ((r - l) * (b - t)) as f64;
            let (joint, min) = if let Some(sea) = &coast {
                let p = part(sea, area, |v| v > 0);
                let score = (p + raw) * 0.5;
                (
                    if p >= 0.85 && part(m, area, |v| v == 2) < 0.15 {
                        score.max(0.75)
                    } else {
                        score
                    },
                    0.55,
                )
            } else {
                (raw, 0.5)
            };
            if joint >= min {
                hits += 1;
                if f == 1. && (joint >= 0.75 || coast.is_none()) {
                    return true;
                }
            }
        }
        hits >= 2
    }
    fn obstacles(&mut self, f: &Image<H>) -> Result<(Vec<u8>, Vec<u8>)> {
        let pier = self.coastal(f)?;
        let mut m = self.terrain.ground.clone().unwrap();
        let mut blocked: Vec<_> = m.iter().map(|&v| u8::from(v == 1)).collect();
        for (is_pier, mask) in [(true, pier.as_ref()), (false, self.terrain.ocean.as_ref())] {
            if let Some(v) = mask {
                for (i, z) in self
                    .cv
                    .resize(v, 1280, 1, (320, 192), NEAREST)
                    .into_iter()
                    .enumerate()
                {
                    if z != 0 {
                        blocked[i] = 1;
                        if is_pier {
                            m[i] = 0
                        }
                    }
                }
            }
        }
        Ok((m, blocked))
    }
    pub fn lane(&mut self, f: &Image<H>, keys: Walk, lost: bool) -> Result<bool> {
        if self.opts.contour && keys.forward > 0 && self.snow(f, self.feet()) {
            return Ok(false);
        }
        self.ground(f, self.feet())?;
        if self.opts.contour && lost && keys.forward > 0 {
            let lane = [74, 35, 246, 94];
            let m = self.terrain.ground.as_ref().unwrap();
            if part(m, lane, |v| v == 3) >= 0.80 && part(m, lane, |v| matches!(v, 1 | 2)) < 0.05 {
                return Ok(false);
            }
        }
        let (m, blocked) = self.obstacles(f)?;
        if keys.forward < 0 {
            let l = if keys.side < 0 { 94 } else { 132 };
            let r = if keys.side > 0 { 226 } else { 188 };
            if part(&blocked, [l, 150, r, 178], |v| v > 0) > 0.
                || self.terrain.reefs.iter().any(|d| {
                    d.rect[0] < (4 * r) as f64 && d.rect[2] > (4 * l) as f64 && d.rect[3] >= 560.
                })
            {
                return Ok(false);
            }
        }
        let sea = if keys.forward > 0 {
            ocean(&self.cv, &m, self.terrain.ocean.as_deref())
        } else {
            vec![]
        };
        let x = 640. + 180. * keys.side as f64;
        Ok(clear(&m, &sea, keys)
            && !self
                .terrain
                .reefs
                .iter()
                .any(|d| d.rect[0] < x + 85. && d.rect[2] > x - 85. && d.rect[3] >= 430.))
    }
    pub fn pulse(&mut self, keys: Walk, duration: f64) -> Result {
        self.walk(keys)?;
        let waited = self.io.wait(duration);
        self.stop()?;
        waited
    }
    pub fn peek(&mut self, f: &Image<H>, lock: &mut Lock, x: f64) -> Result<bool> {
        if lock.exhausted() || self.now() < lock.next_step || !self.held {
            return Ok(false);
        }
        lock.next_step = self.now() + 0.4;
        self.stop()?;
        self.segment(f)?;
        if seagrass(self.terrain.ground.as_ref().unwrap()) {
            return Ok(false);
        }
        let (m, blocked) = self.obstacles(f)?;
        for side in lock.sides(x) {
            let keys = Walk { side, forward: 0 };
            let l = if side < 0 { 100 } else { 178 };
            if !clear(&m, &[], keys)
                || part(&blocked, [l, 119, l + 42, 154], |v| v > 0) > 0.08
                || self.terrain.reefs.iter().any(|d| {
                    d.rect[0] < (4 * (l + 42)) as f64
                        && d.rect[2] > (4 * l) as f64
                        && d.rect[3] > 440.
                })
            {
                continue;
            }
            self.pulse(keys, 0.12)?;
            lock.stepped(side, self.now());
            return Ok(true);
        }
        Ok(false)
    }
}
