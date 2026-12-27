//! A nearby cyan waypoint has a small yellow arrow often classified as a gold fish.
//! Work in the local crop so clipping and half-pixel rounding match the detector.
use crate::bgr_to_hsv;

pub const RADIUS: i32 = 68;

/// Match a white dot inside a charcoal annulus surrounded by a cyan rim.
/// Accepts packed BGR or BGRA. The point is in the input's pixel coordinates.
pub fn near_beacon<const N: usize>(pixels: &[[u8; N]], width: usize, [x, y]: [f64; 2]) -> bool {
    if N < 3
        || width == 0
        || !pixels.len().is_multiple_of(width)
        || !x.is_finite()
        || !y.is_finite()
    {
        return false;
    }
    let bounds = |p: f64, length: usize| {
        let center = p.round_ties_even() as i32;
        let start = center.saturating_sub(RADIUS).max(0) as usize;
        let end = (center.saturating_add(RADIUS + 1).max(0) as usize).min(length);
        (start, end.saturating_sub(start))
    };
    let (left, w) = bounds(x, width);
    let (top, h) = bounds(y, pixels.len() / width);
    if w < 16 || h < 16 {
        return false;
    }
    let pixel = |u: usize, v: usize| {
        let p = pixels[(top + v) * width + left + u];
        [p[0], p[1], p[2]]
    };
    let mut dark = Vec::with_capacity(w * h);
    let mut count = 0;
    for v in 0..h {
        for u in 0..w {
            let p = pixel(u, v);
            let shaded = p.into_iter().all(|c| c <= 105) && bgr_to_hsv(p)[1] <= 95;
            dark.push(shaded);
            count += usize::from(shaded);
        }
    }
    if count < 35 {
        return false;
    }
    let mut stack = Vec::new();
    for start in 0..dark.len() {
        if !std::mem::take(&mut dark[start]) {
            continue;
        }
        let Some([cx, cy, radius]) = component(&mut dark, [w, h], start, &mut stack) else {
            continue;
        };
        if (left as f64 + cx - x).hypot(top as f64 + cy - y) > (radius * 1.85 * 2.45).max(36.) {
            continue;
        }
        let u = cx.round_ties_even() as usize;
        let v = cy.round_ties_even() as usize;
        if !(v - 2..=v + 2)
            .any(|j| (u - 2..=u + 2).any(|i| pixel(i, j).into_iter().any(|c| c >= 155)))
        {
            continue;
        }

        if concentric([w, h], [cx, cy, radius], pixel) {
            return true;
        }
    }
    false
}

// Flood the full 8-connected component even if it outgrows a marker.
// Otherwise a fragment of its edge can become the next candidate.
fn component(
    dark: &mut [bool],
    [w, h]: [usize; 2],
    start: usize,
    stack: &mut Vec<(usize, usize)>,
) -> Option<[f64; 3]> {
    let (u, v) = (start % w, start / w);
    let (mut x0, mut y0, mut x1, mut y1, mut area) = (u, v, u, v, 0);
    stack.push((u, v));
    while let Some((u, v)) = stack.pop() {
        area += 1;
        x0 = x0.min(u);
        y0 = y0.min(v);
        x1 = x1.max(u);
        y1 = y1.max(v);
        for j in v.saturating_sub(1)..=(v + 1).min(h - 1) {
            for i in u.saturating_sub(1)..=(u + 1).min(w - 1) {
                if std::mem::take(&mut dark[j * w + i]) {
                    stack.push((i, j));
                }
            }
        }
    }
    let a = x1 + 1 - x0;
    let b = y1 + 1 - y0;
    if !(35..=480).contains(&area)
        || a.min(b) < 8
        || a.max(b) > 28
        || 100 * a.max(b) > 145 * a.min(b)
    {
        return None;
    }
    let cx = x0 as f64 + a as f64 / 2.;
    let cy = y0 as f64 + b as f64 / 2.;
    let radius = a.max(b) as f64 / 2.;
    Some([cx, cy, radius])
}

fn concentric(
    [w, h]: [usize; 2],
    [cx, cy, radius]: [f64; 3],
    pixel: impl Fn(usize, usize) -> [u8; 3],
) -> bool {
    let ring = |r: f64, percent: usize, accept: fn([u8; 3]) -> bool| {
        let (mut hits, mut valid) = (0, 0);
        for i in 0..16 {
            let angle = (i as f64 * std::f64::consts::FRAC_PI_8) as f32;
            let (sin, cos) = angle.sin_cos();
            let dx = (cx as f32 + r as f32 * cos).round_ties_even() as i32;
            let dy = (cy as f32 + r as f32 * sin).round_ties_even() as i32;
            if dx >= 0 && dy >= 0 && (dx as usize) < w && (dy as usize) < h {
                valid += 1;
                hits += usize::from(accept(bgr_to_hsv(pixel(dx as usize, dy as usize))));
            }
        }
        valid >= 14 && hits * 100 >= percent * valid
    };
    ring((radius * 0.68).max(3.), 75, |[_, s, v]| {
        v <= 115 && s <= 105
    }) && [1.32, 1.5].into_iter().any(|scale| {
        ring((radius * scale).max(6.5), 80, |[h, s, v]| {
            (80..=108).contains(&h) && s >= 90 && v >= 195
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waypoint<const N: usize>(width: usize, x: usize, outer: i32, cyan: bool) -> Vec<[u8; N]> {
        let mut pixels = vec![[0; N]; width * 180];
        for (index, p) in pixels.iter_mut().enumerate() {
            let dx = (index % width) as i32 - x as i32;
            let dy = (index / width) as i32 - 90;
            let d = dx * dx + dy * dy;
            let color = if d <= (outer / 5).pow(2) {
                [245; 3]
            } else if d <= ((outer * 56 + 50) / 100).pow(2) {
                [55, 52, 48]
            } else if cyan && d <= outer * outer {
                [245, 225, 25]
            } else {
                [170, 120, 20]
            };
            p[..3].copy_from_slice(&color);
        }
        pixels
    }

    #[test]
    fn arrow_needs_both_rings_nearby() {
        for (x, r) in [(19, 13), (140, 16), (110, 21)] {
            let arrow = [x as f64 + 28., 90.];
            let view = waypoint::<4>(300, x, r, true);
            assert!(near_beacon(&view, 300, arrow));
            assert!(!near_beacon(&view, 300, [arrow[0] + 40., 90.]));
            assert!(!near_beacon(&waypoint::<3>(300, x, r, false), 300, arrow));
        }
    }

    #[test]
    fn a_shadow_with_a_cyan_rim_still_needs_the_white_center() {
        let mut crop = waypoint::<3>(100, 45, 16, true);
        assert!(near_beacon(&crop, 100, [70.5, 90.]));
        for row in crop.as_chunks_mut::<100>().0.iter_mut().skip(87).take(7) {
            row[42..=48].fill([50; 3]);
        }
        assert!(!near_beacon(&crop, 100, [70.5, 90.]));
    }
}
