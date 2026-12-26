//! Alpha-masked normalized correlation. A coarse match only selects
//! refinements, the final score also bounds absolute color error.
use super::{
    cv::{peak, Cv, AREA, NEAREST},
    icons::{interpolation, size},
};

struct Patch {
    w: usize,
    h: usize,
    bgr: Vec<f32>,
    planes: [Vec<f32>; 3],
    sq: Vec<f32>,
}
impl Patch {
    fn new(data: &[u8], w: usize) -> Self {
        let bgr: Vec<_> = data.iter().map(|&v| v as f32).collect();
        let planes = std::array::from_fn(|i| bgr.iter().skip(i).step_by(3).copied().collect());
        let sq = bgr
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[0] * p[0] + p[1] * p[1] + p[2] * p[2])
            .collect();
        Self {
            w,
            h: data.len() / 3 / w,
            bgr,
            planes,
            sq,
        }
    }
}

struct Entry {
    w: usize,
    h: usize,
    mask: Vec<f32>,
    n: f32,
    centered: Vec<f32>,
    norm: f32,
    values: Vec<u8>,
    energy: f64,
}
impl Entry {
    fn new(
        cv: &Cv,
        bgr: &[u8],
        alpha: &[u8],
        width: usize,
        (w, h): (usize, usize),
        method: i32,
    ) -> Self {
        let values = cv.resize(bgr, width, 3, (w, h), method);
        let mask: Vec<_> = cv
            .resize(alpha, width, 1, (w, h), NEAREST)
            .into_iter()
            .map(|v| if v >= 128 { 1f32 } else { 0. })
            .collect();
        let n = mask.iter().sum::<f32>();
        let mut mean = [0.; 3];
        for (i, &v) in values.iter().enumerate() {
            mean[i % 3] += v as f32 * mask[i / 3]
        }
        let mean = mean.map(|s| s / n.max(1.));
        let centered: Vec<_> = values
            .iter()
            .enumerate()
            .map(|(i, &v)| (v as f32 - mean[i % 3]) * mask[i / 3])
            .collect();
        let norm = centered.iter().map(|&v| (v * v) as f64).sum::<f64>().sqrt() as f32;
        let energy = values
            .iter()
            .enumerate()
            .map(|(i, &v)| (v as f64).powi(2) * mask[i / 3] as f64)
            .sum();
        Self {
            w,
            h,
            mask,
            n,
            centered,
            norm,
            values,
            energy,
        }
    }
    fn fits(&self, w: usize, h: usize) -> bool {
        self.w < w && self.h < h && self.norm > 1e-6 && self.n > 0.
    }
    fn best(&self, cv: &Cv, p: &Patch) -> (f64, usize, usize) {
        let mut map = cv.ccorr(&p.bgr, p.w, &self.centered, self.w, 3);
        let sums = p
            .planes
            .each_ref()
            .map(|plane| cv.ccorr(plane, p.w, &self.mask, self.w, 1));
        let sq = cv.ccorr(&p.sq, p.w, &self.mask, self.w, 1);
        for (i, num) in map.iter_mut().enumerate() {
            let square = sums.iter().map(|s| s[i] * s[i]).sum::<f32>();
            let denom = (sq[i] - square / self.n).max(0.).sqrt() * self.norm;
            *num = if denom > 1e-6 { *num / denom } else { 0. };
        }
        peak(map, p.w - self.w + 1)
    }
    fn refine(&self, cv: &Cv, p: &Patch) -> f64 {
        let (cc, x, y) = self.best(cv, p);
        let (mut diff, mut energy) = (0., 0.);
        for row in 0..self.h {
            let start = ((row + y) * p.w + x) * 3;
            for col in 0..self.w * 3 {
                let i = row * self.w * 3 + col;
                if self.mask[i / 3] == 0. {
                    continue;
                }
                let v = p.bgr[start + col] as f64;
                diff += (v - self.values[i] as f64).powi(2);
                energy += v * v;
            }
        }
        let denom = (energy * self.energy).sqrt();
        if denom > 1e-6 {
            cc.min(1. - diff / denom)
        } else {
            0.
        }
    }
}

pub(super) struct Pyramid(Vec<(Entry, Entry)>);
impl Pyramid {
    pub fn new(cv: &Cv, bgr: &[u8], alpha: &[u8], width: usize, height: usize) -> Self {
        Self(
            (0..13)
                .map(|i| {
                    let s = 0.85 + i as f64 * ((1.45 - 0.85) / 12.);
                    let (w, h) = size(width, height, s);
                    (
                        Entry::new(cv, bgr, alpha, width, (w, h), interpolation(s)),
                        Entry::new(
                            cv,
                            bgr,
                            alpha,
                            width,
                            ((w / 2).max(8), (h / 2).max(8)),
                            AREA,
                        ),
                    )
                })
                .collect(),
        )
    }
    pub fn score(&self, cv: &Cv, data: &[u8], w: usize, h: usize) -> f64 {
        // All accepted purchase panels have previews larger than 96×96.
        let half = Patch::new(&cv.resize(data, w, 3, (w / 2, h / 2), AREA), w / 2);
        let mut hits = Vec::with_capacity(7);
        for (i, (full, small)) in self.0.iter().enumerate().step_by(2) {
            if !full.fits(w, h) || !small.fits(half.w, half.h) {
                continue;
            }
            let (v, x, y) = small.best(cv, &half);
            hits.push((v, i, x * 2, y * 2));
        }
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        let Some(&(_, i, x, y)) = hits.first() else {
            return 0.;
        };
        let mut refine = vec![(i, x, y), (i.wrapping_sub(1), x, y), (i + 1, x, y)];
        if let Some(&(_, j, x, y)) = hits.get(1) {
            refine.push((j, x, y))
        }
        let mut best = 0.;
        for (j, x, y) in refine {
            let Some((entry, _)) = self.0.get(j) else {
                continue;
            };
            if !entry.fits(w, h) {
                continue;
            }
            let (l, t) = (x.saturating_sub(10), y.saturating_sub(10));
            let (r, b) = ((x + entry.w + 10).min(w), (y + entry.h + 10).min(h));
            if r - l < entry.w || b - t < entry.h {
                continue;
            }
            let mut sub = Vec::with_capacity((r - l) * (b - t) * 3);
            for row in t..b {
                sub.extend_from_slice(&data[(row * w + l) * 3..(row * w + r) * 3])
            }
            best = f64::max(best, entry.refine(cv, &Patch::new(&sub, r - l)));
        }
        best
    }
}
