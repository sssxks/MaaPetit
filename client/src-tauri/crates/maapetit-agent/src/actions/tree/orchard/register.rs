//! Match distributed map landmarks and reject ill-conditioned camera transforms.
use super::super::{food::gray, mask};
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Matrix([f64; 9]);
impl Matrix {
    pub const ID: Self = Self([1., 0., 0., 0., 1., 0., 0., 0., 1.]);
    pub fn apply(self, Point(x, y): Point) -> Point {
        let [a, b, c, d, e, f, g, h, i] = self.0;
        let z = g * x + h * y + i;
        Point((a * x + b * y + c) / z, (d * x + e * y + f) / z)
    }
    pub fn project(self, p: Point) -> Result<Point> {
        let q = self.apply(p);
        let x = self.apply(Point(p.0 + 15., p.1));
        let y = self.apply(Point(p.0, p.1 + 15.));
        if [x.0 - q.0 - 15., x.1 - q.1, y.0 - q.0, y.1 - q.1 - 15.]
            .iter()
            .all(|d| d.abs() <= 5.)
        {
            Ok(q)
        } else {
            Err("地图比例或位置变化过大")
        }
    }
    pub fn inverse(self) -> Self {
        let [a, b, c, d, e, f, g, h, i] = self.0;
        Self([
            e * i - f * h,
            c * h - b * i,
            b * f - c * e,
            f * g - d * i,
            a * i - c * g,
            c * d - a * f,
            d * h - e * g,
            b * g - a * h,
            a * e - b * d,
        ])
    }
    pub fn compose(self, b: Self) -> Self {
        Self(std::array::from_fn(|i| {
            (0..3)
                .map(|k| self.0[i / 3 * 3 + k] * b.0[3 * k + i % 3])
                .sum()
        }))
    }
}
type Pair = (Point, Point);
fn fit(pairs: &[Pair], affine: bool) -> Option<Matrix> {
    let n = if affine { 6 } else { 8 };
    let mut normal = [[0.; 9]; 8];
    for &(Point(x, y), Point(u, v)) in pairs {
        for r in [
            [x, y, 1., 0., 0., 0., -u * x, -u * y, u],
            [0., 0., 0., x, y, 1., -v * x, -v * y, v],
        ] {
            for i in 0..n {
                for j in 0..9 {
                    normal[i][j] += r[i] * r[j];
                }
            }
        }
    }
    for k in 0..n {
        let best = (k..n).max_by(|&a, &b| normal[a][k].abs().total_cmp(&normal[b][k].abs()))?;
        normal.swap(k, best);
        let pivot = normal[k][k];
        if pivot.abs() < 1e-9 {
            return None;
        }
        for v in &mut normal[k][k..] {
            *v /= pivot;
        }
        for i in 0..n {
            if i == k {
                continue;
            }
            let factor = normal[i][k];
            for j in k..9 {
                normal[i][j] -= factor * normal[k][j];
            }
        }
    }
    Some(Matrix(std::array::from_fn(|i| {
        if i == 8 {
            1.
        } else {
            normal[i][8]
        }
    })))
}
fn consistent(pairs: &[Pair], affine: bool) -> Result<(Matrix, Vec<Pair>)> {
    let required = if affine { 8 } else { 24 };
    let fraction = if affine { 0.60 } else { 0.21 };
    let err = if affine {
        "附近树冠位移不一致"
    } else {
        "地图拖动后无法对齐"
    };
    if pairs.len() < required {
        return Err(err);
    }
    let mut seed = 0x813d65b9u32;
    let mut best = Vec::new();
    let mut sample = [(Point(0., 0.), Point(0., 0.)); 4];
    for _ in 0..if affine { 300 } else { 2500 } {
        let subset = &mut sample[..if affine { 3 } else { 4 }];
        for p in subset.iter_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *p = pairs[(seed as usize * pairs.len()) >> 32];
        }
        let Some(m) = fit(subset, affine) else {
            continue;
        };
        let keep = || {
            pairs
                .iter()
                .copied()
                .filter(|&(a, b)| m.apply(a).dist(b) <= 3.)
        };
        if keep().count() > best.len() {
            best = keep().collect();
        }
        if best.len() * 10 >= pairs.len() * 9 {
            break;
        }
    }
    if best.len() < required || (best.len() as f64) < fraction * pairs.len() as f64 {
        return Err(err);
    }
    Ok((fit(&best, affine).ok_or(err)?, best))
}
fn cross(a: Point, b: Point, p: Point) -> f64 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}
fn hull(mut pts: Vec<Point>, mark: Option<Point>) -> bool {
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    if mark.is_none() {
        let (lo, hi) = pts
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| {
                (l.min(p.1), h.max(p.1))
            });
        if hi - lo < 150. || pts.last().unwrap().0 - pts[0].0 < 235. {
            return false;
        }
    }
    let mut edges = Vec::new();
    for _ in 0..2 {
        let start = edges.len();
        for &p in &pts {
            while edges.len() >= start + 2
                && cross(edges[edges.len() - 2], edges[edges.len() - 1], p) <= 0.
            {
                edges.pop();
            }
            edges.push(p);
        }
        edges.pop();
        pts.reverse();
    }
    if edges.len() < 3 {
        return false;
    }
    edges.push(edges[0]);
    let mut area = 0.;
    for w in edges.windows(2) {
        area += cross(Point(0., 0.), w[0], w[1]) * 0.5;
        if mark.is_some_and(|p| cross(w[0], w[1], p) < -18. * w[0].dist(w[1])) {
            return false;
        }
    }
    area >= if mark.is_some() { 2200. } else { 18000. }
}

struct Feature {
    at: Point,
    descriptor: [i8; 64],
}
pub(super) struct Features(Vec<Feature>);
impl Features {
    pub fn extract(pixels: &[u8]) -> Self {
        let g: Vec<_> = pixels
            .chunks_exact(3)
            .map(|p| gray([p[0], p[1], p[2]]))
            .collect();
        let mut allowed: Vec<_> = g
            .iter()
            .enumerate()
            .map(|(i, &v)| u8::from(v > 0 && super::map::inside(i % 1280, i / 1280)))
            .collect();
        mask::morph(&mut allowed, &mut vec![0; mask::SIZE], 16, 16, false);
        let mut features = Vec::new();
        // Use the strongest corner in each cell. Keep the descriptor aligned to the map axes.
        for y in (94..543).step_by(12) {
            for x in (100..1156).step_by(12) {
                let mut best = 0;
                let mut at = 0;
                for j in y..y + 12 {
                    for k in x..x + 12 {
                        let i = j * 1280 + k;
                        if allowed[i] == 0 {
                            continue;
                        }
                        let (mut xx, mut yy, mut xy) = (0, 0, 0);
                        for l in [i - 2560, i, i + 2560] {
                            for p in [l - 2, l, l + 2] {
                                let u = g[p + 1] as i32 - g[p - 1] as i32;
                                let v = g[p + 1280] as i32 - g[p - 1280] as i32;
                                xx += u * u;
                                yy += v * v;
                                xy += u * v;
                            }
                        }
                        let score =
                            (xx as i64 * yy as i64 - xy as i64 * xy as i64) / (xx + yy + 1) as i64;
                        if score > best {
                            best = score;
                            at = i;
                        }
                    }
                }
                if best < 160 {
                    continue;
                }
                let raw: [i32; 64] = std::array::from_fn(|n| {
                    let i = at + (n / 8 * 1280 + n % 8) * 3 - 11 * 1281;
                    g[i] as i32 + g[i + 1] as i32 + g[i + 1280] as i32 + g[i + 1281] as i32
                });
                let mean = raw.iter().sum::<i32>() / 64;
                let norm = raw.iter().map(|v| (v - mean).pow(2)).sum::<i32>() as f64;
                if norm < 6400. {
                    continue;
                }
                let scale = 280. / norm.sqrt();
                features.push(Feature {
                    at: Point((at % 1280) as f64, (at / 1280) as f64),
                    descriptor: raw.map(|v| ((v - mean) as f64 * scale) as i8),
                });
            }
        }
        Self(features)
    }
    pub fn register(&self, live: &Self) -> Result<Matrix> {
        if self.0.len().min(live.0.len()) < 24 {
            return Err("地图参照物不足");
        }
        let mut pairs = Vec::new();
        for a in &live.0 {
            let (mut first, mut second, mut matched) = (i32::MAX, i32::MAX, None);
            for b in &self.0 {
                let mut d = 0;
                for i in 0..64 {
                    d += (a.descriptor[i] as i32 - b.descriptor[i] as i32).pow(2);
                }
                if d < first {
                    second = first;
                    first = d;
                    matched = Some(b.at);
                } else if d < second {
                    second = d;
                }
            }
            if first * 16 < second * 9 {
                pairs.push((a.at, matched.unwrap()));
            }
        }
        if pairs.len() < 24 {
            return Err("地图匹配不稳定");
        }
        let (m, good) = consistent(&pairs, false)?;
        if !hull(good.iter().map(|p| p.1).collect(), None) {
            return Err("地图特征过于集中");
        }
        Ok(m)
    }
}
pub(super) fn refine(base: &[u8], live: &[u8], mark: Point, m: Matrix) -> Result<Point> {
    let expected = m.project(mark)?;
    let a: Vec<_> = super::map::candidates(live)
        .into_iter()
        .filter(|p| mark.dist(*p) <= 145.)
        .collect();
    let b: Vec<_> = super::map::candidates(base)
        .into_iter()
        .filter(|p| expected.dist(*p) <= 185.)
        .collect();
    if a.len().min(b.len()) < 8 {
        return Err("拖图后附近的树冠参照不足");
    }
    let predicted: Vec<_> = a.iter().map(|&p| m.apply(p)).collect();
    let nearest = |p: Point, v: &[Point]| {
        v.iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| p.dist(**a).total_cmp(&p.dist(**b)))
            .unwrap()
            .0
    };
    let mut pairs = Vec::new();
    for (i, &p) in predicted.iter().enumerate() {
        let q = b[nearest(p, &b)];
        if q.dist(p) < 14. && nearest(q, &predicted) == i {
            pairs.push((a[i], q));
        }
    }
    if pairs.len() < 8 {
        return Err("树冠与参考地图未能一一匹配");
    }
    let (m, good) = consistent(&pairs, true)?;
    if !hull(good.iter().map(|p| p.0).collect(), Some(mark)) {
        return Err("拖图后的参照物未覆盖角色附近");
    }
    let [a, b, _, c, d, ..] = m.0;
    let (x, y, z) = (
        (a - 1.).powi(2) + c * c,
        b * b + (d - 1.).powi(2),
        (a - 1.) * b + c * (d - 1.),
    );
    let norm = ((x + y + (x - y).hypot(2. * z)) * 0.5).sqrt();
    let q = m.apply(mark);
    if norm <= 0.28 && q.dist(expected) < 14. {
        Ok(q)
    } else {
        Err("局部坐标与地图比例不一致")
    }
}
