//! Long-baseline motion check. The bundled OpenCV C API has no ORB
//! constructor. Use oriented FAST and a fixed rotated BRIEF sampling pattern.
use super::{
    super::cv::{Cv, AREA, NEAREST},
    shore::expand,
    Point,
};
use image::GrayImage;
use imageproc::corners::oriented_fast;
struct Feature {
    at: Point,
    bits: [u64; 4],
}
pub(super) struct Landmarks(Vec<Feature>);
fn random(seed: &mut u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed
}
impl Landmarks {
    pub fn extract(cv: &Cv, frame: &[u8], ocean: &[u8]) -> Self {
        let gray = cv.gray(&cv.resize(frame, 1280, 3, (640, 360), AREA), 640);
        let mask = expand(&cv.resize(ocean, 1280, 1, (640, 360), NEAREST), 640, 12, 1);
        let image = GrayImage::from_raw(640, 360, gray).unwrap();
        let mut cells = [0; 240];
        let mut out = vec![];
        let mut seed = 0x517ca26;
        let tests: [(f32, f32); 512] = std::array::from_fn(|_| {
            let mut offset = || (random(&mut seed) % 27) as f32 - 13.;
            (offset(), offset())
        });
        for c in oriented_fast(&image, Some(20), 1500, 31, None) {
            let (x, y) = (c.corner.x as usize, c.corner.y as usize);
            if mask[y * 640 + x] != 0
                || !(65..300).contains(&y)
                || y < 136 && x < 210
                || y < 165 && x < 185
                || y >= 235 && x >= 555
                || y >= 260 && x >= 480
                || x.abs_diff(320).pow(2) + y.abs_diff(205).pow(2) <= 75 * 75
            {
                continue;
            }
            let cell = &mut cells[y / 32 * 20 + x / 32];
            if *cell >= 3 {
                continue;
            }
            *cell += 1;
            let (sin, cos) = c.orientation.sin_cos();
            let intensity = |(dx, dy): (f32, f32)| {
                let u = (x as f32 + dx * cos - dy * sin).round() as usize;
                let v = (y as f32 + dx * sin + dy * cos).round() as usize;
                let mut sum = 0u32;
                for row in v - 2..=v + 2 {
                    for col in u - 2..=u + 2 {
                        sum += image.as_raw()[row * 640 + col] as u32
                    }
                }
                sum
            };
            let mut bits = [0u64; 4];
            for (i, pair) in tests.chunks_exact(2).enumerate() {
                if intensity(pair[0]) < intensity(pair[1]) {
                    bits[i / 64] |= 1 << (i % 64)
                }
            }
            out.push(Feature {
                at: (x as f64, y as f64),
                bits,
            })
        }
        Self(out)
    }
    pub fn displacement(&self, next: &Self) -> Option<(usize, f64)> {
        if self.0.len().min(next.0.len()) < 12 {
            return None;
        }
        let mut pairs = vec![];
        for a in &self.0 {
            let (mut first, mut second, mut at) = (257, 257, (0., 0.));
            for b in &next.0 {
                let d = a
                    .bits
                    .iter()
                    .zip(b.bits)
                    .map(|(x, y)| (x ^ y).count_ones())
                    .sum::<u32>();
                if d < first {
                    second = first;
                    first = d;
                    at = b.at
                } else if d < second {
                    second = d
                }
            }
            if first * 100 < second * 78 {
                pairs.push((a.at, at))
            }
        }
        if pairs.len() < 14 {
            return None;
        }
        let mut best = vec![];
        let mut seed = 0x982abf;
        for _ in 0..500 {
            let mut sample = || pairs[random(&mut seed) as usize % pairs.len()];
            let ((x, y), (u, v)) = sample();
            let ((x2, y2), (u2, v2)) = sample();
            let (dx, dy, du, dv) = (x2 - x, y2 - y, u2 - u, v2 - v);
            let den = dx * dx + dy * dy;
            if den == 0. {
                continue;
            }
            let a = (dx * du + dy * dv) / den;
            let b = (dx * dv - dy * du) / den;
            if !(0.85..=1.18).contains(&a.hypot(b)) {
                continue;
            }
            let inliers = pairs
                .iter()
                .copied()
                .filter(|&((px, py), (qx, qy))| {
                    let ex = (px - x) * a - (py - y) * b + u - qx;
                    let ey = (px - x) * b + (py - y) * a + v - qy;
                    ex * ex + ey * ey <= 16.
                })
                .collect::<Vec<_>>();
            if inliers.len() > best.len() {
                best = inliers;
                if best.len() == pairs.len() {
                    break;
                }
            }
        }
        if best.len() < 14 {
            return None;
        }
        let mut cells = [false; 112];
        let (mut l, mut t, mut r, mut bottom) = (640f64, 360f64, 0f64, 0f64);
        let mut sums = [0.; 4];
        for &((x, y), (u, v)) in &best {
            cells[y as usize / 48 * 14 + x as usize / 48] = true;
            l = l.min(x);
            t = t.min(y);
            r = r.max(x);
            bottom = bottom.max(y);
            for (s, z) in sums.iter_mut().zip([x, y, u, v]) {
                *s += z
            }
        }
        if cells.into_iter().filter(|&v| v).count() < 4 || (r - l).hypot(bottom - t) < 120. {
            return None;
        }
        let [x, y, u, v] = sums.map(|s| s / best.len() as f64);
        let (mut a, mut b, mut den) = (0., 0., 0.);
        for &((px, py), (qx, qy)) in &best {
            let (dx, dy, du, dv) = (px - x, py - y, qx - u, qy - v);
            a += dx * du + dy * dv;
            b += dx * dv - dy * du;
            den += dx * dx + dy * dy
        }
        Some((
            best.len(),
            2. * ((b * (320. - x) + a * (210. - y)) / den + v - 210.),
        ))
    }
}
