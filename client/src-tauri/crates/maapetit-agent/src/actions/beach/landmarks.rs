//! Long-baseline motion check. The bundled OpenCV C API has no ORB
//! constructor. Use oriented FAST and a fixed rotated BRIEF sampling pattern.
use super::{
    super::cv::{Cv, AREA, NEAREST},
    shore::expand,
    Point,
};

// FAST-9 score is the strongest contrast maintained for nine consecutive
// samples. Compute all arcs together instead of binary-searching thresholds.
fn contrast(g: &[u8], i: usize, w: usize) -> u8 {
    let a = i - 3 * w;
    let b = i + 3 * w;
    let ring = [
        a,
        a + 1,
        i - 2 * w + 2,
        i - w + 3,
        i + 3,
        i + w + 3,
        i + 2 * w + 2,
        b + 1,
        b,
        b - 1,
        i + 2 * w - 2,
        i + w - 3,
        i - 3,
        i - w - 3,
        i - 2 * w - 2,
        a - 1,
    ]
    .map(|j| g[j]);
    let (mut low, mut high) = (ring, ring);
    for step in [1, 2, 4, 1] {
        let (mut l, mut h) = (low, high);
        l.rotate_left(step);
        h.rotate_left(step);
        for j in 0..16 {
            low[j] = low[j].min(l[j]);
            high[j] = high[j].max(h[j]);
        }
    }
    let white = low.into_iter().max().unwrap();
    let dark = high.into_iter().min().unwrap();
    white
        .saturating_sub(g[i])
        .max(g[i].saturating_sub(dark))
        .saturating_sub(1)
}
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
// Match the Harris response used to rank FAST candidates before cell bucketing.
fn harris(g: &[u8], w: usize, i: usize) -> i64 {
    let (mut xx, mut xy, mut yy) = (0i64, 0i64, 0i64);
    for row in 0..7 {
        let start = i - 3 * w - 3 + row * w;
        for j in start..start + 7 {
            let d = |k: usize, step: usize| g[k + step] as i64 - g[k - step] as i64;
            let x = 2 * d(j, 1) + d(j - w, 1) + d(j + w, 1);
            let y = 2 * d(j, w) + d(j - 1, w) + d(j + 1, w);
            xx += x * x;
            yy += y * y;
            xy += x * y;
        }
    }
    xx * yy - xy * xy - (xx + yy).pow(2) / 25
}
fn corners(g: &[u8], w: usize, mask: &[u8], scale: f64, budget: usize) -> Vec<(u8, usize)> {
    let h = g.len() / w;
    let mut scores = vec![0u8; w * h];
    let mut corners = vec![];
    let xs = (0..w)
        .map(|x| (x as f64 * scale).round() as usize)
        .collect::<Vec<_>>();
    // An arc of nine samples crosses both a horizontal and a vertical
    // extremum of the same polarity. Reject flat pixels in batches.
    let mut candidates = vec![0u8; w * h];
    let start = 31 * w;
    let end = g.len() - start;
    let range = |offset: usize| &g[offset..offset + end - start];
    let (left, right, top, bottom, center) = (
        range(start - 3),
        range(start + 3),
        range(start - 3 * w),
        range(start + 3 * w),
        range(start),
    );
    for (i, value) in candidates[start..end].iter_mut().enumerate() {
        let c = center[i];
        let (l, r, t, b) = (left[i], right[i], top[i], bottom[i]);
        let high = l.max(r).min(t.max(b));
        let low = l.min(r).max(t.min(b));
        *value = u8::from(high.saturating_sub(c).max(c.saturating_sub(low)) > 20);
    }
    for row in 31..h - 31 {
        let y = (row as f64 * scale).round() as usize;
        if !(65..300).contains(&y) {
            continue;
        }
        for col in 31..w - 31 {
            let i = row * w + col;
            if candidates[i] == 0 {
                continue;
            }
            let x = xs[col];
            if mask[y * 640 + x] != 0
                || y < 136 && x < 210
                || y < 165 && x < 185
                || y >= 235 && x >= 555
                || y >= 260 && x >= 480
                || x.abs_diff(320).pow(2) + y.abs_diff(205).pow(2) <= 75 * 75
            {
                continue;
            }
            let score = contrast(g, i, w);
            if score >= 20 {
                scores[i] = score;
                corners.push((score, i));
            }
        }
    }
    corners.retain(|&(score, i)| {
        [
            i - (w + 1),
            i - w,
            i - (w - 1),
            i - 1,
            i + 1,
            i + (w - 1),
            i + w,
            i + (w + 1),
        ]
        .into_iter()
        .all(|j| scores[j] < score)
    });
    corners.sort_unstable_by_key(|&(s, _)| std::cmp::Reverse(s));
    corners.truncate(2 * budget);
    corners.sort_by_cached_key(|&(_, i)| std::cmp::Reverse(harris(g, w, i)));
    corners
}
impl Landmarks {
    pub fn extract(cv: &Cv, frame: &[u8], ocean: &[u8]) -> Self {
        let mut gray = cv.gray(&cv.resize(frame, 1280, 3, (640, 360), AREA), 640);
        let mask = expand(&cv.resize(ocean, 1280, 1, (640, 360), NEAREST), 640, 12, 1);
        let mut cells = [0; 240];
        let mut out = vec![];

        let mut w = 640;
        for (level, budget) in [273, 227].into_iter().enumerate() {
            let scale = 1.2f64.powi(level as i32);
            let (width, h) = (
                (640. / scale).round() as usize,
                (360. / scale).round() as usize,
            );
            if level > 0 {
                gray = cv.resize(&gray, w, 1, (width, h), super::super::cv::LINEAR);
            }
            w = width;
            let mut integral = vec![0u32; (w + 1) * (h + 1)];
            for (y, row) in gray.chunks_exact(w).enumerate() {
                let mut sum = 0;
                for (x, &v) in row.iter().enumerate() {
                    sum += v as u32;
                    integral[(y + 1) * (w + 1) + x + 1] = integral[y * (w + 1) + x + 1] + sum;
                }
            }
            let g = gray.as_slice();
            let mut seed = 0x517ca26;
            let tests: [(f32, f32); 512] = std::array::from_fn(|_| {
                let mut offset = || (random(&mut seed) % 27) as f32 - 13.;
                (offset(), offset())
            });
            for (_, i) in corners(g, w, &mask, scale, budget).into_iter().take(budget) {
                let (x, y) = (i % w, i / w);
                let at = (x as f64 * scale, y as f64 * scale);
                let cell = &mut cells[at.1 as usize / 32 * 20 + at.0 as usize / 32];
                if *cell >= 3 {
                    continue;
                }
                *cell += 1;
                let mut dx = 0;
                let mut dy = 0;
                for row in y - 15..=y + 15 {
                    let v = row as i32 - y as i32;
                    let radius = ((225 - v * v) as f32).sqrt().round() as usize;
                    for col in x - radius..=x + radius {
                        let g = g[row * w + col] as i32;
                        dx += (col as i32 - x as i32) * g;
                        dy += v * g;
                    }
                }
                let (sin, cos) = (dy as f32).atan2(dx as f32).sin_cos();
                let intensity = |(dx, dy): (f32, f32)| {
                    let u = (x as f32 + dx * cos - dy * sin).round() as usize;
                    let v = (y as f32 + dx * sin + dy * cos).round() as usize;
                    let i = (v - 2) * (w + 1) + u - 2;
                    let bottom = i + 5 * (w + 1);
                    integral[i] + integral[bottom + 5] - integral[bottom] - integral[i + 5]
                };
                let mut bits = [0u64; 4];
                for (i, pair) in tests.chunks_exact(2).enumerate() {
                    if intensity(pair[0]) < intensity(pair[1]) {
                        bits[i / 64] |= 1 << (i % 64)
                    }
                }
                out.push(Feature { at, bits })
            }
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
        if !(0.85..=1.18).contains(&(a.hypot(b) / den)) {
            return None;
        }
        Some((
            best.len(),
            2. * ((b * (320. - x) + a * (210. - y)) / den + v - 210.),
        ))
    }
}

#[test]
fn fast_arcs_match_opencv_without_nonmaximum_suppression() {
    let mut seed = 12345;
    let g = (0..4096)
        .map(|_| random(&mut seed) as u8)
        .collect::<Vec<_>>();
    // cv2.FastFeatureDetector_create(threshold, False, TYPE_9_16).
    // Count and sum linear positions before masking out HUD and water.
    for (threshold, expected) in [
        (20, (855, 1778607)),
        (40, (471, 1000012)),
        (80, (101, 217328)),
        (120, (9, 20898)),
    ] {
        let mut actual = (0, 0);
        for y in 3..61 {
            for x in 3..61 {
                let i = y * 64 + x;
                if contrast(&g, i, 64) >= threshold {
                    actual.0 += 1;
                    actual.1 += i;
                }
            }
        }
        assert_eq!(actual, expected);
    }
}
#[test]
fn yaw_around_feet_and_lateral_slide_do_not_count_as_forward_progress() {
    let points = |angle: f64, shift: f64| {
        let (sin, cos) = angle.to_radians().sin_cos();
        Landmarks(
            (0..30)
                .map(|i| {
                    let x = (i % 6) as f64 * 48. - 120.;
                    let y = (i / 6) as f64 * 32. - 64.;
                    Feature {
                        at: (
                            320. + x * cos - y * sin + angle * 6.,
                            210. + y * cos + x * sin + shift,
                        ),
                        bits: [1 << i; 4],
                    }
                })
                .collect(),
        )
    };
    for shift in [0., 18.] {
        let (inliers, dy) = points(0., 0.).displacement(&points(12., shift)).unwrap();
        assert_eq!(inliers, 30);
        assert!((dy - 2. * shift).abs() < 1e-6);
    }
}
