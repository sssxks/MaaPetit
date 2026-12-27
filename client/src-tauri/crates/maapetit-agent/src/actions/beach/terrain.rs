use super::{
    tracking::{dist, project},
    Detection, Point,
};
use petit_hud::bgr_to_hsv;

pub(super) fn snow(frame: &[u8], x: usize, y: usize, w: usize, h: usize) -> f64 {
    let mut white = 0;
    for row in (y..y + h).step_by(4) {
        for col in (x..x + w).step_by(4) {
            let i = 3 * (1280 * row + col);
            let [_, s, v] = bgr_to_hsv([frame[i], frame[i + 1], frame[i + 2]]);
            white += usize::from(s <= 54 && v >= 165);
        }
    }
    white as f64 / (w.div_ceil(4) * h.div_ceil(4)) as f64
}
pub(super) fn on_snow(frame: &[u8], (x, y): Point) -> bool {
    let (x, y) = (x.round_ties_even() as usize, y.round_ties_even() as usize);
    (72..=1208).contains(&x)
        && (108..=680).contains(&y)
        && [x - 70, x + 28]
            .into_iter()
            .all(|a| snow(frame, a, y - 12, 42, 50) >= 0.73)
}
fn grid((x, y): Point) -> (usize, usize) {
    (
        ((x * 0.25).round_ties_even() as usize).min(319),
        ((y * (192. / 720.)).round_ties_even() as usize).min(191),
    )
}
pub(super) fn coverage(
    mask: &[u8],
    width: usize,
    [left, top, right, bottom]: [usize; 4],
    test: impl Fn(u8) -> bool,
) -> f64 {
    if right <= left || bottom <= top {
        return 0.;
    }
    let mut count = 0;
    for row in top..bottom {
        for &v in &mask[row * width + left..row * width + right] {
            count += usize::from(test(v));
        }
    }
    count as f64 / ((right - left) * (bottom - top)) as f64
}
fn patch(m: &[u8], p: Point, r: usize) -> [f64; 4] {
    let (x, y) = grid(p);
    let mut counts = [0u32; 4];
    for row in y.saturating_sub(r)..(y + r + 1).min(192) {
        for &v in &m[row * 320 + x.saturating_sub(r)..row * 320 + (x + r + 1).min(320)] {
            counts[v as usize] += 1;
        }
    }
    let area = counts.iter().sum::<u32>() as f64;
    counts.map(|n| n as f64 / area)
}

pub(super) struct Skip {
    pub target: Detection,
    pub conflict: bool,
    pub until: f64,
    pub yaw: f64,
    pub pitch: i32,
}
#[derive(Default)]
pub(super) struct Terrain {
    pub ground: Option<Vec<u8>>,
    pub ocean: Option<Vec<u8>>,
    pub reefs: Vec<Detection>,
    pub skip: Option<Skip>,
}
pub(super) struct Filter {
    pub now: f64,
    pub yaw: f64,
    pub pitch: i32,
    pub scale: f64,
    pub min: Option<f64>,
    pub contour: bool,
    pub patrol_only: bool,
    pub update_reefs: bool,
}
impl Terrain {
    pub fn deep(&self, p: Point) -> bool {
        let coast = self.ocean.as_ref().map(|m| {
            let (x, y) = (
                (p.0.round_ties_even() as usize).min(1279),
                (p.1.round_ties_even() as usize).min(719),
            );
            coverage(
                m,
                1280,
                [
                    x.saturating_sub(8),
                    y.saturating_sub(8),
                    (x + 9).min(1280),
                    (y + 9).min(720),
                ],
                |v| v > 0,
            )
        });
        let Some(m) = &self.ground else {
            return coast.is_some_and(|v| v >= 0.70);
        };
        let [other, deep, shoal, _] = patch(m, p, 4);
        let Some(c) = coast else {
            return shoal == 0. && deep >= 0.90;
        };
        (deep + c) * 0.5 >= 0.65
            || (c >= 0.85 && other < 0.20 && shoal < 0.20)
            || (shoal == 0. && deep >= 0.92 && c >= 0.25)
    }
    pub fn inland(&self, p: Point) -> bool {
        self.ground.as_ref().is_some_and(|m| {
            let [other, deep, shoal, _] = patch(m, p, 6);
            deep == 0. && shoal == 0. && other >= 0.85
        })
    }
    pub fn filter(&mut self, frame: &[u8], hits: &[Detection], f: Filter) -> Vec<Detection> {
        if f.update_reefs {
            self.reefs.clear();
            self.reefs.extend(hits.iter().copied().filter(|d| {
                let [a, b, c, e] = d.rect;
                if d.id != 14 || d.score < 0.45 || e < 275. {
                    return false;
                }
                self.ground.as_ref().is_none_or(|m| {
                    let (l, t) = grid((a, b));
                    let (r, b) = grid((c, e));
                    coverage(
                        m,
                        320,
                        [
                            l.saturating_sub(10),
                            t.saturating_sub(6),
                            (r + 10).min(320),
                            (b + 14).min(192),
                        ],
                        |v| matches!(v, 1 | 2),
                    ) >= 0.08
                })
            }));
        }
        if f.patrol_only {
            return vec![];
        }
        if self.skip.as_ref().is_some_and(|s| f.now >= s.until) {
            self.skip = None;
        }
        let mut disputed = None;
        let mut skipped = self.skip.as_ref().and_then(|s| {
            let shift = project(f.yaw - s.yaw, f.pitch - s.pitch, f.scale);
            if s.conflict {
                let (x, y) = s.target.center();
                disputed = Some((x + shift.0, y + shift.1));
            }
            s.target.associate(hits, shift)
        });
        let warnings: Vec<_> = hits
            .iter()
            .copied()
            .filter(|d| matches!(d.id, 6 | 9) && d.center().1 >= 80.)
            .collect();
        let mut out = Vec::new();
        for &d in hits {
            if d.id > 10 {
                continue;
            }
            if skipped == Some(d) {
                skipped = None;
                continue;
            }
            let p = d.center();
            if p.1 < 80.
                || (matches!(d.id, 1 | 2 | 5 | 6) && disputed.is_some_and(|q| dist(p, q) <= 55.))
            {
                continue;
            }
            if f.min.is_some_and(|min| {
                d.score < min || (d.id < 5 && self.inland(p)) || (f.contour && on_snow(frame, p))
            }) {
                continue;
            }
            if self.deep(p)
                || hits
                    .iter()
                    .any(|s| s.id == 13 && s.score >= 0.25 && s.contains(p, 18.))
            {
                continue;
            }
            if !warnings.is_empty() && !matches!(d.id, 6 | 9) {
                if d.associate(&warnings, (0., 0.))
                    .is_some_and(|w| d.contains(w.center(), 0.))
                {
                    continue;
                }
                out.push(d.warning_match(&warnings, (0., 0.)).unwrap_or(d));
            } else {
                out.push(d)
            }
        }
        out
    }
}
impl Detection {
    fn contains(self, (x, y): Point, pad: f64) -> bool {
        let [a, b, c, d] = self.rect;
        a - pad <= x && x <= c + pad && b - pad <= y && y <= d + pad
    }
    pub fn verified(self, local: &[Self]) -> Option<Self> {
        let radius = ((self.rect[2] - self.rect[0]) * 0.45).clamp(12., 35.);
        let best = local
            .iter()
            .filter(|d| dist(d.center(), self.center()) <= radius)
            .min_by(|a, b| b.score.total_cmp(&a.score))?;
        (best.species() == 7 && self.score.max(best.score) >= 0.40).then_some(if best.id == 9 {
            *best
        } else {
            self
        })
    }
}
