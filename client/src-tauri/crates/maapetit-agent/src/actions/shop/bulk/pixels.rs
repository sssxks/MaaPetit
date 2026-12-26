use super::{round, Modal, Point, Roi};
use std::cell::OnceCell;

pub(super) const W: i32 = 1280;
pub(super) const H: i32 = 720;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Dialog {
    Single,
    Pair(Point),
}

pub(super) struct Pixels<'a> {
    data: &'a [u8],
    pub view: super::viewport::View,
    cream: OnceCell<Vec<(Roi, i32)>>,
}

pub(super) fn bounds(x: i32, y: i32, r: i32, b: i32) -> Roi {
    let (x, y) = (x.max(0), y.max(0));
    [x, y, r.min(W) - x, b.min(H) - y]
}
fn patch((x, y): Point, dx: i32, dy: i32) -> Roi {
    bounds(x - dx, y - dy, x + dx, y + dy)
}
fn dark([b, g, r]: [i32; 3]) -> bool {
    b < 85 && g < 85 && r < 85
}

impl<'a> Pixels<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        assert_eq!(data.len(), (W * H * 3) as usize);
        Self {
            data,
            view: super::viewport::REFERENCE,
            cream: OnceCell::new(),
        }
    }
    pub(super) fn rows(&self, [x, y, w, h]: Roi) -> impl Iterator<Item = &'a [u8]> {
        let data = self.data;
        (y..y + h).map(move |row| {
            let start = ((row * W + x) * 3) as usize;
            &data[start..start + 3 * w as usize]
        })
    }
    pub fn crop(&self, roi: Roi) -> Vec<u8> {
        let mut out = Vec::with_capacity((roi[2] * roi[3] * 3) as usize);
        for row in self.rows(roi) {
            out.extend_from_slice(row)
        }
        out
    }
    pub fn sample(&self, roi: Roi, step: usize) -> impl Iterator<Item = [i32; 3]> + 'a {
        self.rows(roi).step_by(step).flat_map(move |row| {
            row.as_chunks::<3>()
                .0
                .iter()
                .step_by(step)
                .map(|p| [p[0] as i32, p[1] as i32, p[2] as i32])
        })
    }
    pub fn ratio(&self, roi: Roi, p: impl Fn([i32; 3]) -> bool) -> f64 {
        self.sample(roi, 1).filter(|&v| p(v)).count() as f64 / (roi[2] * roi[3]) as f64
    }
    pub fn mean(&self, roi: Roi) -> f64 {
        let sum: u32 = self.rows(roi).flatten().map(|&v| v as u32).sum();
        sum as f64 / (roi[2] * roi[3] * 3) as f64
    }
    pub fn underlined(&self, [x, y, w, h]: Roi) -> bool {
        let [x, y, w, h] = bounds(x - 20, y + h, x + w + 20, y + h + 36);
        if w < 20 || h < 6 {
            return false;
        }
        let (mut peak, mut total) = (0., 0.);
        for row in y..y + h {
            let bright = self.ratio([x, row, w, 1], |[b, g, r]| {
                r >= 225 && g >= 220 && b >= 185 && r - b <= 55
            });
            peak = f64::max(peak, bright);
            total += bright;
        }
        peak >= 0.55 && total / h as f64 >= 0.10
    }

    // Label horizontal runs with 8-connectivity, including diagonal contact.
    // Keep the first label as root for stable ordering on equal areas.
    fn components(&self, accept: impl Fn(i32, i32, i32) -> bool) -> Vec<(Roi, i32)> {
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i]
            }
            i
        }
        let mut parent = Vec::new();
        let mut runs: Vec<(i32, i32, i32)> = Vec::new();
        let mut prev = 0..0;
        for (y, row) in self
            .data
            .as_chunks::<{ W as usize * 3 }>()
            .0
            .iter()
            .enumerate()
        {
            let start = runs.len();
            let mut first = prev.start;
            let mut left = None;
            for (x, p) in row.as_chunks::<3>().0.iter().chain([&[0u8; 3]]).enumerate() {
                let x = x as i32;
                if x < W && accept(p[0] as i32, p[1] as i32, p[2] as i32) {
                    left.get_or_insert(x);
                } else if let Some(l) = left.take() {
                    let i = runs.len();
                    parent.push(i);
                    runs.push((l, x, y as i32));
                    while first < prev.end && runs[first].1 < l {
                        first += 1
                    }
                    for (j, run) in runs.iter().enumerate().take(prev.end).skip(first) {
                        if run.0 > x {
                            break;
                        }
                        let a = root(&mut parent, i);
                        let b = root(&mut parent, j);
                        parent[a.max(b)] = a.min(b);
                    }
                }
            }
            prev = start..runs.len();
        }
        let mut stats = vec![([W, H, 0, 0], 0); runs.len()];
        for (i, (l, r, y)) in runs.into_iter().enumerate() {
            let ([x0, y0, x1, y1], area) = &mut stats[root(&mut parent, i)];
            *x0 = (*x0).min(l);
            *y0 = (*y0).min(y);
            *x1 = (*x1).max(r);
            *y1 = y + 1;
            *area += r - l;
        }
        stats.retain_mut(|([x, y, w, h], area)| {
            *w -= *x;
            *h -= *y;
            *area > 0
        });
        stats
    }
    pub fn footers(&self) -> Vec<Roi> {
        let mut out: Vec<_> = self
            .components(|b, g, r| {
                (45..=82).contains(&r)
                    && (45..=82).contains(&g)
                    && (42..=80).contains(&b)
                    && (r - g).abs() < 15
                    && (r - b).abs() < 16
            })
            .into_iter()
            .filter(|([_, _, w, h], a)| {
                (105..=245).contains(w) && (28..=80).contains(h) && *a >= 2200
            })
            .map(|(roi, _)| roi)
            .collect();
        out.sort_by_key(|[x, y, ..]| (y / 80, *x));
        out
    }
    fn panel(&self, min_w: i32, max_w: i32, min_h: i32) -> Option<Modal> {
        self.cream
            .get_or_init(|| {
                self.components(|b, g, r| {
                    b >= 199
                        && g >= 219
                        && r >= 223
                        && (r - g).abs() < 16
                        && (8..=42).contains(&(r - b))
                })
            })
            .iter()
            .filter(|([_, _, w, h], _)| {
                (min_w..=max_w).contains(w)
                    && (min_h..=650).contains(h)
                    && (1.45..=2.15).contains(&(*w as f64 / *h as f64))
            })
            .min_by_key(|(_, a)| -*a)
            .map(|(roi, _)| Modal(*roi))
    }
    fn buttons(&self, m: Modal) -> bool {
        let [_, _, w, h] = m.0;
        let (w, h) = (w as f64, h as f64);
        for p in [m.cancel(), m.buy()] {
            if self.ratio(
                patch(p, round(0.08 * w).max(12), round(0.04 * h).max(8)),
                dark,
            ) < 0.45
            {
                return false;
            }
        }
        let [x, y, w, h] = patch(
            m.at(0.5, 0.902),
            round(0.008 * w).max(3),
            round(0.055 * h).max(8),
        );
        (y..y + h)
            .all(|row| self.ratio([x, row, w, 1], |p| p.into_iter().all(|c| c >= 198)) >= 0.75)
    }
    pub fn unexpected(&self) -> Option<Dialog> {
        let m = self.panel(380, 1080, 200)?;
        Some(if self.buttons(m) {
            Dialog::Pair(m.cancel())
        } else {
            Dialog::Single
        })
    }
    pub fn modal(&self) -> Option<Modal> {
        let m = self.panel(450, 1050, 260)?;
        let [_, y, w, h] = m.0;
        let (w, h) = (w as f64, h as f64);
        let top = (y - round(0.095 * h)).max(0);
        if w / h > 1.98 || !self.buttons(m) || y - 2 - top < 10 {
            return None;
        }
        for (l, r) in [(0.08, 0.32), (0.68, 0.88)] {
            let roi = bounds(m.at(l, 0.).0, top, m.at(r, 0.).0, y - 2);
            if self.ratio(roi, |[b, g, r]| {
                b.min(g).min(r) >= 35
                    && b.max(g) <= 98
                    && r <= 102
                    && r.max(g).max(b) - r.min(g).min(b) <= 22
            }) < 0.55
            {
                return None;
            }
        }
        let plate = patch(
            m.at(0.20, 0.45),
            round(0.085 * w).max(16),
            round(0.145 * h).max(16),
        );
        if self.ratio(plate, |[b, g, r]| {
            b > r + 16 && g > r + 8 && b >= 120 && r <= 165
        }) < 0.12
        {
            return None;
        }
        let coin = m.region(0.68, 0.64, 0.92, 0.78);
        (self.ratio(coin, |[b, g, r]| {
            r >= 185 && g >= 130 && b <= 125 && r - b >= 75
        }) >= 0.015)
            .then_some(m)
    }
    pub fn full(&self, m: Modal) -> bool {
        let bar = m.region(0.72, 0.51, 0.83, 0.59);
        let plus = m.region(0.855, 0.51, 0.905, 0.59);
        self.ratio(bar, |[b, g, r]| r > 210 && g > 170 && b < 140 && r - b > 80) >= 0.30
            && self.ratio(bar, dark) <= 0.10
            && self.ratio(plus, dark) < 0.08
            && self.ratio(plus, |[b, g, r]| {
                (100..=175).contains(&r) && (r - g).abs() <= 18 && (r - b).abs() <= 18
            }) >= 0.15
    }
    pub fn reward_banner(&self) -> bool {
        self.mean([0, 0, 102, 57]) < 105.
            && self.ratio(bounds(537, 100, 870, 165), |[b, g, r]| {
                r > 205 && g > 180 && b < 150 && r - b > 75
            }) >= 0.025
            && self.ratio(bounds(512, 640, 768, 691), |[b, g, r]| {
                r > 180 && g > 175 && b > 155
            }) >= 0.015
    }
}

impl Modal {
    fn region(self, l: f64, t: f64, r: f64, b: f64) -> Roi {
        let (x, y) = self.at(l, t);
        let (r, b) = self.at(r, b);
        bounds(x, y, r, b)
    }
}
