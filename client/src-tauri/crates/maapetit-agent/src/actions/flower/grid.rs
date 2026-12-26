//! Recover the local coarse grid from its filled intersections. The outline
//! of a preview can supply a false half-step, so fit a common phase first.
use super::Screen;
use petit_flower::{Frame, Grid, Point, Vector};

fn intersections(frame: &Screen, (x, y): Point) -> Vec<Vector> {
    let left = (x - 210).max(0) as usize;
    let top = (y - 210).max(0) as usize;
    let width = ((x + 211).min(1280) as usize).saturating_sub(left);
    let height = ((y + 211).min(720) as usize).saturating_sub(top);
    if width < 50 || height < 50 {
        return Vec::new();
    }
    let stride = width + 1;
    let mut white = vec![0i32; width * height];
    let mut sums = vec![(0i64, 0i64); stride * (height + 1)];
    for row in 0..height {
        let (mut s, mut ss) = (0, 0);
        for col in 0..width {
            let [b, g, r] = frame.bgr(col + left, row + top);
            let value = b.min(g).min(r);
            white[row * width + col] = i32::from(value);
            s += i64::from(value);
            ss += i64::from(value) * i64::from(value);
            let p = row * stride + col + 1;
            sums[p + stride] = (s + sums[p].0, ss + sums[p].1);
        }
    }
    let rect = |x: usize, y: usize, w: usize, h: usize| {
        let p = y * stride + x;
        let (a, b, c, d) = (
            sums[p],
            sums[p + w],
            sums[p + h * stride],
            sums[p + h * stride + w],
        );
        (a.0 + d.0 - b.0 - c.0, a.1 + d.1 - b.1 - c.1)
    };
    // 15×15 cross with a central diamond. Each run is centered horizontally.
    const RADII: [usize; 15] = [1, 1, 1, 1, 2, 3, 7, 7, 7, 3, 2, 1, 1, 1, 1];
    let lit = RADII.iter().map(|r| (2 * r + 1) as i64).sum::<i64>();
    let mut scores = vec![0.; width * height];
    let mut candidates = Vec::new();
    for y in 7..height - 7 {
        for x in 7..width - 7 {
            let (s, ss) = rect(x - 7, y - 7, 15, 15);
            let variance = 225 * ss - s * s;
            if variance == 0 {
                continue;
            }
            let weighted = RADII
                .iter()
                .enumerate()
                .map(|(i, r)| rect(x - r, y + i - 7, 2 * r + 1, 1).0)
                .sum::<i64>();
            let score =
                (225 * weighted - s * lit) as f64 / ((variance * lit * (225 - lit)) as f64).sqrt();
            if score > 0.62 {
                scores[y * width + x] = score;
                if white[y * width + x] > 68 {
                    candidates.push((x, y, score));
                }
            }
        }
    }
    let mut peaks = vec![false; width * height];
    for (x, y, score) in candidates {
        if (y - 6..=y + 6).any(|row| {
            scores[row * width + x - 6..=row * width + x + 6]
                .iter()
                .any(|v| *v > score)
        }) {
            continue;
        }
        let pixel = |i: usize, j: usize| white[(y + j - 7) * width + x + i - 7];
        let floor = (3..12)
            .flat_map(|j| (3..12).map(move |i| pixel(i, j)))
            .min()
            .unwrap();
        let bright = |i, j| pixel(i, j) > floor + if floor >= 120 { 20 } else { 38 };
        let count = |a: usize, b: usize| {
            (a..b)
                .map(|j| (a..b).filter(|&i| bright(i, j)).count())
                .sum::<usize>()
        };
        let filled = count(3, 12);
        if filled < 49 && (filled < 32 || count(5, 10) < 22) {
            continue;
        }
        if floor >= 120 {
            let arms = (3..12)
                .map(|i| {
                    [bright(1, i), bright(13, i), bright(i, 1), bright(i, 13)]
                        .into_iter()
                        .filter(|v| *v)
                        .count()
                })
                .sum::<usize>();
            if arms > 12 {
                continue;
            }
        }
        peaks[y * width + x] = true;
    }
    // Exact integer sums can give a single diamond several tied maxima.
    petit_flower::components(&mut peaks, width)
        .into_iter()
        .map(|b| {
            (
                (left + b.x) as f64 + (b.width - 1) as f64 * 0.5,
                (top + b.y) as f64 + (b.height - 1) as f64 * 0.5,
            )
        })
        .collect()
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    let n = values.len();
    (values[n / 2] + values[(n - 1) / 2]) * 0.5
}

fn spacing(points: &[Vector], vertical: bool) -> Option<Vector> {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for &(x, y) in points {
        let mut best = None;
        let mut length = 91.;
        for &(u, v) in points {
            let (dx, dy) = (u - x, v - y);
            let (along, across) = if vertical { (dy, dx) } else { (dx, dy) };
            if along <= 0. || across.abs() >= along * 0.74 {
                continue;
            }
            let d = dx.hypot(dy);
            if d > 36. && d < length {
                best = Some((dx, dy));
                length = d;
            }
        }
        if let Some((dx, dy)) = best {
            xs.push(dx);
            ys.push(dy);
        }
    }
    (xs.len() >= 4).then(|| (median(xs), median(ys)))
}

fn project((x, y): Vector, u: Vector, v: Vector) -> Option<Vector> {
    let det = u.0 * v.1 - v.0 * u.1;
    (det.abs() > 1e-7).then(|| ((x * v.1 - y * v.0) / det, (u.0 * y - u.1 * x) / det))
}

// The normal equations have three columns for an affine fit and seven for
// two axes sharing the same perspective coefficient. Reject a missing pivot.
fn fit<const N: usize>(samples: impl Iterator<Item = ([f64; N], f64)>) -> Option<[f64; N]> {
    let mut matrix = [[0.; N]; N];
    let mut rhs = [0.; N];
    for (row, value) in samples {
        for i in 0..N {
            rhs[i] += row[i] * value;
            for j in 0..N {
                matrix[i][j] += row[i] * row[j];
            }
        }
    }
    for i in 0..N {
        let p = (i..N).max_by(|&a, &b| matrix[a][i].abs().total_cmp(&matrix[b][i].abs()))?;
        matrix.swap(i, p);
        rhs.swap(i, p);
        let pivot = matrix[i][i];
        if pivot.abs() < 1e-8 {
            return None;
        }
        for v in &mut matrix[i][i..] {
            *v /= pivot;
        }
        let row = matrix[i];
        rhs[i] /= pivot;
        for k in 0..N {
            if i == k {
                continue;
            }
            let factor = matrix[k][i];
            for (value, coefficient) in matrix[k][i..].iter_mut().zip(&row[i..]) {
                *value -= factor * coefficient;
            }
            rhs[k] -= factor * rhs[i];
        }
    }
    Some(rhs)
}

fn lattice(points: &[Vector], cursor: Point) -> Option<Grid> {
    if !(9..=150).contains(&points.len()) {
        return None;
    }
    let right = spacing(points, false)?;
    let down = spacing(points, true)?;
    let mut best = Vec::new();
    let mut inliers = Vec::new();
    for &(ax, ay) in points {
        inliers.clear();
        for &(x, y) in points {
            let (u, v) = project((x - ax, y - ay), right, down)?;
            let (u, v) = (u.round_ties_even(), v.round_ties_even());
            let dx = x - ax - u * right.0 - v * down.0;
            let dy = y - ay - u * right.1 - v * down.1;
            if dx * dx + dy * dy < 25. {
                inliers.push(([u, v, 1.], x, y));
            }
        }
        if inliers.len() > best.len() {
            std::mem::swap(&mut best, &mut inliers);
        }
    }
    if best.len() < 9 {
        return None;
    }
    let [ux, vx, x] = fit(best.iter().map(|&(r, x, _)| (r, x)))?;
    let [uy, vy, y] = fit(best.iter().map(|&(r, _, y)| (r, y)))?;
    let (u, v) = (ux.hypot(uy), vx.hypot(vy));
    if !(0.9..1.11).contains(&(u / v)) || (ux * vx + uy * vy).abs() >= 0.08 * u * v {
        return None;
    }
    let (right, down) = ((ux, uy), (vx, vy));
    let (c, r) = project((cursor.0 as f64 - x, cursor.1 as f64 - y), right, down)?;
    let (c, r) = (c.floor() + 0.5, r.floor() + 0.5);
    let center = (
        (x + c * ux + r * vx).round_ties_even() as i32,
        (y + c * uy + r * vy).round_ties_even() as i32,
    );
    let extent = best
        .iter()
        .map(|v| v.0[1])
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), y| {
            (lo.min(y), hi.max(y))
        });
    let perspective = if extent.1 - extent.0 >= 4. {
        fit(best.iter().flat_map(|&([a, b, _], x, y)| {
            let (i, j) = (a - c, b - r);
            let (x, y) = (x - center.0 as f64, y - center.1 as f64);
            [
                ([i, j, 1., 0., 0., 0., x * j], x),
                ([0., 0., 0., i, j, 1., y * j], y),
            ]
        }))
        .map(|p| p[6])
        .filter(|v| (0.0..0.01).contains(v))
        .unwrap_or_default()
    } else {
        0.
    };
    Some(Grid {
        center,
        right,
        down,
        perspective,
    })
}

pub(super) fn near(frame: &Screen, cursor: Point) -> Option<Grid> {
    lattice(&intersections(frame, cursor), cursor)
}

// Compare independent map patches, skipping nearly flat ground and the
// inventory. Coarse candidates are rescored using every second source pixel.
pub(super) fn moved(before: &Screen, after: &Screen) -> bool {
    use super::screen::correlation;
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for y in [208usize, 380] {
        for x in [220usize, 430, 640, 850, 1060] {
            let patch: Vec<_> = (0..3600)
                .map(|i| before.bgr(x - 60 + 2 * (i % 60), y - 60 + 2 * (i / 60))[1])
                .collect();
            let sum = patch.iter().map(|&p| i64::from(p)).sum::<i64>();
            let squares = patch.iter().map(|&p| i64::from(p).pow(2)).sum::<i64>();
            if squares * 3600 - sum * sum < 9 * 3600 * 3600 {
                continue;
            }
            let mut best = 0.66;
            let mut shift = None;
            let mut check = |dx: usize, dy: usize| {
                let pair = |i: usize| {
                    (
                        [patch[i]],
                        [after.bgr(x - 136 + 2 * (dx + i % 60), y - 136 + 2 * (dy + i / 60))[1]],
                    )
                };
                if correlation((0..3600).step_by(47).map(pair)).is_none_or(|s| s < 0.4) {
                    return false;
                }
                if let Some(score) = correlation((0..3600).map(pair)) {
                    if score > best {
                        best = score;
                        shift = Some((dx as f64 - 38., dy as f64 - 38.));
                    }
                }
                best >= 0.98
            };
            if !check(38, 38) {
                for dy in 0..=76 {
                    for dx in 0..=76 {
                        check(dx, dy);
                    }
                }
            }
            if let Some((dx, dy)) = shift {
                xs.push(dx);
                ys.push(dy);
            }
        }
    }
    xs.len() >= 3 && median(xs).abs().max(median(ys).abs()) >= 2.
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn perspective_comes_from_supported_rows() {
        let points: Vec<_> = (-4..4)
            .flat_map(|i| {
                (-4..4).map(move |j| {
                    let (u, v) = (i as f64 + 0.5, j as f64 + 0.5);
                    let f = 1. / (1. - 0.0055 * v);
                    ((640. + u * 41.4 * f).round(), (360. + v * 40.8 * f).round())
                })
            })
            .collect();
        let grid = lattice(&points, (640, 360)).unwrap();
        assert!((grid.perspective - 0.0055).abs() < 0.001);
        assert!((grid.pitch() - 41.4).abs() < 0.5);
    }

    #[test]
    fn diamond_junctions_locate_the_tile_but_plain_crossings_do_not() {
        let mut screen = Screen(image::RgbImage::new(1280, 720));
        for radius in [0, 4] {
            for y in 150..571 {
                for x in 430..851 {
                    let dx = (x as i32 - 620)
                        .rem_euclid(40)
                        .min((620 - x as i32).rem_euclid(40));
                    let dy = (y as i32 - 340)
                        .rem_euclid(40)
                        .min((340 - y as i32).rem_euclid(40));
                    let v = if dx == 0 || dy == 0 || dx + dy <= radius {
                        190
                    } else {
                        60
                    };
                    screen.0[(x, y)] = image::Rgb([v; 3]);
                }
            }
            let grid = near(&screen, (640, 360));
            if radius == 0 {
                assert!(grid.is_none());
            } else {
                assert_eq!(grid.unwrap().center, (640, 360));
            }
        }
    }
}
