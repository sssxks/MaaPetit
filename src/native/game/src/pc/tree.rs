//! Locate the white road in the desktop side view. The sorting and
//! sampling order also feed row correction at the edge of a tile.

// NumPy default_rng(1) uses PCG64, low half first, for bounded 32-bit samples.
fn pairs(n: usize) -> [(usize, usize); 400] {
    let mut state = 207833532711051698738587646355624148094u128;
    let mut high = None;
    let seq: [usize; 800] = std::array::from_fn(|_| {
        loop {
            let x = high.take().unwrap_or_else(|| {
                state = state
                    .wrapping_mul(47026247687942121848144207491837523525)
                    .wrapping_add(194290289479364712180083596243593368443);
                let z = ((state ^ (state >> 64)) as u64).rotate_right((state >> 122) as u32);
                high = Some((z >> 32) as u32);
                z as u32
            });
            let v = x as u64 * n as u64;
            if v as u32 >= (n as u32).wrapping_neg() % n as u32 {
                break (v >> 32) as usize;
            }
        }
    });
    std::array::from_fn(|i| (seq[i], seq[i + 400]))
}
type Point = (f64, f64);

pub struct TreeRoadFit {
    pub center_y: f64,
    pub slope: f64,
    pub inliers: Vec<Point>,
}

/// Fit y = center_y + slope * (x - 640) on a 1280×720 capture. Keep
/// the strongest line near the player's feet and one point per column.
pub fn fit_tree_road(p: &[Point]) -> Option<TreeRoadFit> {
    if p.len() < 8 || p.len() > u32::MAX as usize {
        return None;
    }
    let mut best = 0.;
    let mut q = Vec::new();
    for (i, j) in pairs(p.len()) {
        let (x, y) = p[i];
        let dx = p[j].0 - x;
        if dx.abs() < 40. {
            continue;
        }
        let k = (p[j].1 - y) / dx;
        let y0 = y + k * (640. - x);
        if k.abs() > 0.25 || !(370.0..=545.).contains(&y0) {
            continue;
        }
        let good = || {
            p.iter()
                .copied()
                .filter(|&(x, y)| (y - (y0 + k * (x - 640.))).abs() < 4.)
        };
        let s = good().count() as f64 - 0.001 * (y0 - 450.).abs();
        if s > best {
            best = s;
            q = good().collect();
        }
    }
    if q.len() < 8 {
        return None;
    }
    let regress = |q: &[Point]| {
        let x = q.iter().map(|p| p.0).sum::<f64>() / q.len() as f64;
        let y = q.iter().map(|p| p.1).sum::<f64>() / q.len() as f64;
        let k = q.iter().map(|p| (p.0 - x) * (p.1 - y)).sum::<f64>()
            / q.iter().map(|p| (p.0 - x).powi(2)).sum::<f64>();
        (y + k * (640. - x), k)
    };
    let (y, k) = regress(&q);
    let err = |p: &Point| (p.1 - (y + k * (p.0 - 640.))).abs();
    q.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| err(a).total_cmp(&err(b))));
    q.dedup_by(|a, b| a.0 == b.0);
    let (y, k) = regress(&q);
    k.is_finite().then_some(TreeRoadFit {
        center_y: y,
        slope: k,
        inliers: q,
    })
}

/// Combine all visible tiles into one displacement along the current row.
/// Unconfirmed inferred tiles must be removed before calling this function.
pub fn align_tree_tiles(known: impl Iterator<Item = (f64, u32)> + Clone, seen: &[f64]) -> f64 {
    let mut best = (0, 0, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut correction = 0.;
    for &position in seen {
        for (at, _) in known.clone().filter(|(at, _)| (at - position).abs() <= 95.) {
            let shift = tenth(at - position);
            let (mut count, mut votes, mut sum) = (0, 0u64, 0.);
            for &x in seen {
                let error = |at: f64| (at - (x + shift)).abs();
                if let Some((point, hits)) = known
                    .clone()
                    .min_by(|a, b| error(a.0).total_cmp(&error(b.0)))
                    .filter(|&(point, _)| error(point) <= 20.)
                {
                    count += 1;
                    votes += u64::from(hits);
                    sum += point - x;
                }
            }
            // The original candidates are sorted from negative to positive.
            // Resolve ties in the same order without allocating or sorting.
            let rank = (count, votes, -shift.abs(), -shift);
            if count > 0 && rank > best {
                best = rank;
                correction = if count >= 2 {
                    sum / f64::from(count)
                } else if votes >= 2 && sum.abs() <= 40. {
                    sum * 0.5
                } else {
                    0.
                };
            }
        }
    }
    correction
}

fn tenth(x: f64) -> f64 {
    let scaled = x * 10.;
    // An inexact product can land on half a tenth. Keep the direction
    // of the rounding error to match round(x, 1) on the input value.
    let rounded = if scaled.fract().abs() == 0.5 {
        let error = x.mul_add(10., -scaled);
        if error > 0. {
            scaled.ceil()
        } else if error < 0. {
            scaled.floor()
        } else {
            scaled.round_ties_even()
        }
    } else {
        scaled.round_ties_even()
    };
    rounded / 10.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligned_pairs_can_shift_a_row_by_half_a_tile_but_one_hit_cannot() {
        let both = [(100., 1), (300., 1)];
        for drift in [-95., 95., 94.99, -94.99] {
            let fix = align_tree_tiles(both.into_iter(), &[100. - drift, 300. - drift]);
            assert!((fix - drift).abs() < 1e-12);
        }
        assert_eq!(align_tree_tiles(both.into_iter(), &[4.99, 204.99]), 0.);
        assert_eq!(align_tree_tiles(both.into_iter(), &[110.]), 0.);
        assert_eq!(align_tree_tiles([(100., 2)].into_iter(), &[110.]), -5.);
        assert_eq!([1.15, -1.15, 0.25].map(tenth), [1.1, -1.1, 0.2]);
    }

    #[test]
    fn reject_vertical_samples_and_keep_the_closest_point_per_column() {
        assert!(fit_tree_road(&[(640., 450.); 12]).is_none());
        let mut points: Vec<_> = (0..32)
            .map(|i| (80. + i as f64 * 32., 415. + i as f64 * 2.))
            .collect();
        points.extend([(80., 417.), (112., 241.), (144., 616.)]);
        let road = fit_tree_road(&points).unwrap();
        assert_eq!(road.center_y, 450.);
        assert_eq!(road.slope, 0.0625);
        assert_eq!(road.inliers, points[..32]);
    }
}
