use super::super::{super::template::hsv, food::gray};
pub(super) fn visibility(f: &[u8]) -> f64 {
    let mut leaves = 0;
    for y in 322..470 {
        for x in 585..695 {
            let p = &f[3 * (y * 1280 + x)..];
            let [h, s, _] = hsv(p[2] as i32, p[1] as i32, p[0] as i32);
            leaves += i32::from(h > 24 && h < 100 && s > 38);
        }
    }
    1. - leaves as f64 / (148. * 110.)
}
type Position = (i32, i32);
pub(super) struct Scene {
    levels: Vec<Vec<u8>>,
    points: Vec<Position>,
}
fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    (samples[(samples.len() - 1) / 2] + samples[samples.len() / 2]) * 0.5
}
impl Scene {
    pub fn new(frame: &[u8]) -> Self {
        let mut pixels = vec![0; 640 * 360];
        let mut valid = vec![false; 640 * 360];
        for y in 0..360 {
            for x in 0..640 {
                let i = 6 * (1280 * y + x);
                let rgb = std::array::from_fn(|c| {
                    ((frame[i + c] as u16
                        + frame[i + 3 + c] as u16
                        + frame[i + 3840 + c] as u16
                        + frame[i + 3843 + c] as u16
                        + 2)
                        / 4) as u8
                });
                pixels[y * 640 + x] = gray(rgb);
                if !(78..295).contains(&y)
                    || !(82..552).contains(&x)
                    || (115..274).contains(&y) && (267..373).contains(&x)
                    || y < 120 && x < 190
                    || y >= 166 && x < 164
                    || y >= 173 && x >= 396
                {
                    continue;
                }
                let [h, s, v] = hsv(rgb[2] as i32, rgb[1] as i32, rgb[0] as i32);
                valid[y * 640 + x] = v >= 15 && !(h > 36 && h < 97 && s > 100);
            }
        }
        let mut corners = Vec::new();
        for (i, &ok) in valid.iter().enumerate() {
            if !ok {
                continue;
            }
            let (mut xx, mut yy, mut xy) = (0., 0., 0.);
            for j in 0..5 {
                for k in 0..5 {
                    let p = i + j * 640 + k - 1282;
                    let dx = pixels[p + 1] as f64 - pixels[p - 1] as f64;
                    let dy = pixels[p + 640] as f64 - pixels[p - 640] as f64;
                    xx += dx * dx;
                    yy += dy * dy;
                    xy += dx * dy;
                }
            }
            let score = xx + yy - (xx - yy).hypot(2. * xy);
            if score > 0. {
                corners.push((score, ((i % 640) as i32, (i / 640) as i32)));
            }
        }
        corners.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut points: Vec<Position> = Vec::new();
        for &(s, (x, y)) in &corners {
            if points.len() == 128 || s < corners[0].0 * 0.009 {
                break;
            }
            if points
                .iter()
                .all(|&(a, b)| (a - x).pow(2) + (b - y).pow(2) >= 49)
            {
                points.push((x, y));
            }
        }
        let mut levels = vec![pixels];
        for level in 1..=3 {
            let w = 640 >> level;
            let prev = &levels[level - 1];
            let mut small = vec![0; w * (360 >> level)];
            for (i, v) in small.iter_mut().enumerate() {
                let j = (i / w * 2 * w + i % w) * 2;
                *v = ((prev[j] as u16
                    + prev[j + 1] as u16
                    + prev[j + w * 2] as u16
                    + prev[j + w * 2 + 1] as u16
                    + 2)
                    / 4) as u8;
            }
            levels.push(small);
        }
        Self { levels, points }
    }
    fn follow(&self, other: &Self, (x, y): Position) -> Option<Position> {
        let (mut u, mut v) = (0, 0);
        for level in (0..=3).rev() {
            let (w, h) = (640 >> level, 360 >> level);
            let (a, b) = (x >> level, y >> level);
            if a < 5 || b < 5 || a >= w - 5 || b >= h - 5 {
                return None;
            }
            let (dx, dy) = (2 * u, 2 * v);
            let radius = if level == 3 { 6 } else { 2 };
            let mut best = i32::MAX;
            for j in dy - radius..=dy + radius {
                for i in dx - radius..=dx + radius {
                    if a + i < 5 || a + i >= w - 5 || b + j < 5 || b + j >= h - 5 {
                        continue;
                    }
                    let mut cost = 0;
                    for row in b - 5..=b + 5 {
                        let p = (row * w + a - 5) as usize;
                        let q = ((row + j) * w + a + i - 5) as usize;
                        for k in 0..11 {
                            cost += (self.levels[level][p + k] as i32
                                - other.levels[level][q + k] as i32)
                                .pow(2);
                        }
                        if cost >= best {
                            break;
                        }
                    }
                    if cost < best {
                        best = cost;
                        u = i;
                        v = j;
                    }
                }
            }
            if best == i32::MAX {
                return None;
            }
        }
        Some((x + u, y + v))
    }
    fn vectors(&self, b: &Self) -> Option<[Vec<Position>; 2]> {
        if self.points.len().min(b.points.len()) < 10 {
            return None;
        }
        let mut sides = [Vec::new(), Vec::new()];
        let mut n = 0;
        for &(x, y) in &self.points {
            let Some(p) = self.follow(b, (x, y)) else {
                continue;
            };
            let Some((a, c)) = b.follow(self, p) else {
                continue;
            };
            if (x - a).pow(2) + (y - c).pow(2) > 2 {
                continue;
            }
            n += 1;
            if !(265..=375).contains(&x) {
                sides[usize::from(x > 375)].push((x - p.0, y - p.1));
            }
        }
        (n >= 8 && n * 100 >= 22 * self.points.len()).then_some(sides)
    }
    pub fn restored(&self, b: &Self) -> bool {
        self.vectors(b).is_some_and(|s| {
            s.iter().all(|v| {
                v.len() >= 4
                    && median(v.iter().map(|&(x, y)| (x as f64).hypot(y as f64)).collect()) <= 3.
            })
        })
    }
    pub fn response(&self, b: &Self) -> Option<f64> {
        let sides = self.vectors(b)?;
        if sides.iter().any(|s| s.len() < 5) {
            return None;
        }
        let [(a, x), (c, y)] = sides.map(|s| {
            (
                median(s.iter().map(|p| p.0 as f64).collect()),
                median(s.iter().map(|p| p.1 as f64).collect()),
            )
        });
        let dy = (x + y) / 2.;
        ((x - y).abs() <= 1.4f64.max(dy.abs() * 0.55) && (a + c).abs() <= 3f64.max(dy.abs()))
            .then_some(dy)
    }
    pub fn unchanged(&self, b: &Self) -> bool {
        [(120, 265, 165, 262), (80, 170, 382, 530)]
            .into_iter()
            .all(|(y, h, x, w)| {
                let diff = (y..h)
                    .map(|j| {
                        (x..w)
                            .filter(|&k| {
                                self.levels[0][j * 640 + k].abs_diff(b.levels[0][j * 640 + k]) > 12
                            })
                            .count()
                    })
                    .sum::<usize>();
                diff * 25 < (h - y) * (w - x)
            })
    }
}
