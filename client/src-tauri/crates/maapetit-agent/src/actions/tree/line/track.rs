use super::{Branch, Tile, View};

impl Tile {
    fn dist(self, b: Self) -> f64 {
        (self.dx - b.dx).hypot(self.dy - b.dy)
    }
    fn moved(mut self, x: f64, y: f64) -> Self {
        self.dx += x;
        self.dy += y;
        self
    }
    fn rotate(&mut self, k: i32) {
        for _ in 0..k.abs() {
            (self.dx, self.dy) = (
                self.dy / 0.75 * k.signum() as f64,
                -self.dx * 0.75 * k.signum() as f64,
            );
        }
        self.side = self.dx.signum() as i32;
    }
    fn ready(self) -> bool {
        self.side != 0 && (-24.0..=85.).contains(&self.dy)
    }
}

struct Seen {
    tile: Tile,
    hits: u32,
    misses: u32,
}
#[derive(Default)]
pub(super) struct Track {
    done: Vec<Tile>,
    seen: Vec<Seen>,
    cleared: [Option<f64>; 2],
    position: f64,
}
pub(super) struct Targets {
    pub ready: Option<Tile>,
    pub confirm: Option<Tile>,
    pub approach: Option<f64>,
    pub hidden: Option<Tile>,
    pub behind: Option<Tile>,
}
fn match_tile(t: Tile, tiles: &[Tile], used: &mut [bool], same_side: bool) -> Option<Tile> {
    let mut best = None;
    let mut distance = 55.;
    for (i, &p) in tiles.iter().enumerate() {
        if used[i] || same_side && p.side != t.side {
            continue;
        }
        let d = p.dist(t);
        if d <= distance {
            distance = d;
            best = Some(i);
        }
    }
    best.map(|i| {
        used[i] = true;
        tiles[i]
    })
}

impl Track {
    pub(super) fn shift(&mut self, x: f64, y: f64) {
        for t in self
            .done
            .iter_mut()
            .chain(self.seen.iter_mut().map(|s| &mut s.tile))
        {
            *t = t.moved(x, y);
        }
        self.position += y;
    }
    pub(super) fn turn(&mut self, k: i32) {
        self.done.retain_mut(|t| {
            t.rotate(k);
            t.dx.abs() <= 260. && (-320.0..=600.).contains(&t.dy)
        });
        self.seen.retain_mut(|s| {
            s.tile.rotate(k);
            (45.0..=170.).contains(&s.tile.dx.abs()) && (-260.0..=85.).contains(&s.tile.dy)
        });
        self.reset_position();
    }
    pub(super) fn reset_position(&mut self) {
        self.position = 0.;
        self.cleared = [None, None];
    }
    pub(super) fn update(&mut self, v: &View, progress: f64, shift: f64, ai: bool) -> Targets {
        let pts = &v.tiles;
        if !self.done.is_empty() && (12.0..=150.).contains(&shift.abs()) {
            let score = |dx: f64| {
                let mut n = 0;
                let mut err = 0.;
                for p in &self.done {
                    let t = p.moved(dx, progress);
                    let d = pts.iter().map(|q| q.dist(t)).fold(f64::INFINITY, f64::min);
                    if d <= 55. {
                        n += 1;
                        err -= d;
                    }
                }
                (n, err)
            };
            if pts.is_empty() || score(shift) > score(0.) {
                self.shift(shift, 0.)
            }
        }
        self.shift(0., progress);
        let mut used = vec![false; pts.len()];
        self.done.retain_mut(|m| {
            if let Some(p) = match_tile(*m, pts, &mut used, false) {
                *m = p;
            }
            (-320.0..=600.).contains(&m.dy)
        });
        let fresh: Vec<_> = pts
            .iter()
            .enumerate()
            .filter(|(i, t)| !used[*i] && t.side != 0)
            .map(|(_, &t)| t)
            .collect();
        used.fill(false);
        self.seen.retain_mut(|s| {
            if let Some(t) = match_tile(s.tile, &fresh, &mut used, true) {
                s.tile = t;
                s.hits += 1;
                s.misses = 0;
            } else {
                s.misses += 1;
            }
            s.misses <= 3
                && (-260.0..=85.).contains(&s.tile.dy)
                && !self.done.iter().any(|t| t.dist(s.tile) <= 55.)
        });
        for (i, &t) in fresh.iter().enumerate() {
            if !used[i] && (-260.0..=85.).contains(&t.dy) {
                self.seen.push(Seen {
                    tile: t,
                    hits: 1,
                    misses: 0,
                });
            }
        }
        let trusted = |t: &Tile| {
            t.area >= if ai { 650 } else { 1200 }
                || self.seen.iter().any(|s| {
                    s.hits >= 2
                        && s.misses == 0
                        && s.tile.side == t.side
                        && (s.tile.dx - t.dx).abs() < 1.
                        && (s.tile.dy - t.dy).abs() < 1.
                })
        };
        let closest = |a: &Tile, b: &Tile| a.dy.abs().total_cmp(&b.dy.abs());
        let candidates = fresh.iter().copied().filter(|t| t.ready());
        let ready = candidates.clone().filter(trusted).min_by(closest);
        let confirm = candidates.min_by(closest);
        let missed = self
            .seen
            .iter()
            .filter(|s| s.misses > 0 && s.hits >= 2)
            .map(|s| s.tile);
        let approach = fresh
            .iter()
            .copied()
            .chain(missed.clone())
            .map(|t| t.dy)
            .filter(|dy| (-170.0..-24.).contains(dy))
            .max_by(f64::total_cmp);
        let hidden = missed.filter(|t| t.ready()).min_by(closest);
        let eligible = |t: &Tile| {
            t.area >= 1200
                && self.cleared[usize::from(t.side > 0)]
                    .is_none_or(|pos| self.position - t.dy > pos)
                && !self
                    .done
                    .iter()
                    .any(|m| m.dx * t.side as f64 > 0. && (m.dy - t.dy).abs() <= 85.)
        };
        let behind = if ai {
            fresh
                .iter()
                .copied()
                .filter(eligible)
                .filter(|t| {
                    t.dy > 85.
                        && t.dy <= 260.
                        && v.behind as f64 >= t.dy - 35.
                        && self.position >= t.dy + 20.
                })
                .min_by(|a, b| {
                    a.dy.total_cmp(&b.dy)
                        .then(a.dx.abs().total_cmp(&b.dx.abs()))
                })
        } else {
            None
        };
        if let Some(b) = behind.filter(|_| ready.is_none() && hidden.is_none()) {
            for t in fresh
                .iter()
                .copied()
                .filter(eligible)
                .filter(|p| p.side != b.side && (p.dy - b.dy).abs() <= 45.)
            {
                if let Some(s) = self
                    .seen
                    .iter_mut()
                    .find(|s| s.tile.side == t.side && s.tile.dist(t) <= 55.)
                {
                    s.tile = t;
                    s.hits = s.hits.max(2);
                    s.misses = 0;
                } else {
                    self.seen.push(Seen {
                        tile: t,
                        hits: 2,
                        misses: 0,
                    });
                }
            }
        }
        Targets {
            ready,
            confirm,
            approach,
            hidden,
            behind,
        }
    }
    pub(super) fn confirm(&self, t: Tile, v: &View) -> Option<Tile> {
        v.tiles
            .iter()
            .copied()
            .filter(|p| {
                p.side == t.side && p.dist(t) <= 55. && !self.done.iter().any(|m| m.dist(*p) <= 55.)
            })
            .min_by(|a, b| a.dist(t).total_cmp(&b.dist(t)))
    }
    pub(super) fn clear(&mut self, t: Tile) {
        let edge = &mut self.cleared[usize::from(t.side > 0)];
        *edge = Some(
            edge.unwrap_or(f64::NEG_INFINITY)
                .max(self.position - t.dy + 40.),
        );
    }
    pub(super) fn anchor(
        &mut self,
        ready: Tile,
        chopped: Tile,
        shift: f64,
        live: Option<View>,
    ) -> f64 {
        let expected = chopped.moved(shift, 0.);
        let found = live.and_then(|v| {
            v.tiles
                .into_iter()
                .rev()
                .filter(|t| t.dist(expected) <= 80.)
                .min_by(|a, b| a.dist(expected).total_cmp(&b.dist(expected)))
        });
        let tile = found.unwrap_or(expected);
        let dy = tile.dy - ready.dy;
        self.shift(
            if found.is_some() {
                tile.dx - ready.dx
            } else {
                shift
            },
            dy,
        );
        self.done.push(tile);
        self.seen.retain(|s| s.tile.dist(tile) > 55.);
        self.clear(tile);
        dy
    }
}

pub(super) fn corner(prev: Option<Branch>, v: &View, skip: i32) -> Option<Branch> {
    if let Some(old) = prev {
        let mut same = v
            .branches
            .iter()
            .copied()
            .filter(|b| b.side == old.side && b.side != skip && b.dy <= 155.);
        if let Some(mut b) = same
            .clone()
            .filter(|b| (b.dy - old.dy).abs() <= 150.)
            .min_by(|a, b| (a.dy - old.dy).abs().total_cmp(&(b.dy - old.dy).abs()))
        {
            b.jog |= old.jog;
            return Some(b);
        }
        if same.next().is_none() && v.ahead >= 40 && v.ahead as f64 > -old.dy + 112.5 && !v.hidden
            || old.dy > 155.
        {
            return None;
        }
        return Some(old);
    }
    v.branches
        .iter()
        .copied()
        .rev()
        .filter(|b| b.side != skip && b.dy <= 40.)
        .max_by(|a, b| a.dy.total_cmp(&b.dy))
}

pub(super) fn progress(a: &View, b: &View, expected: f64, shift: f64) -> Option<f64> {
    let lo = 0.35 * expected;
    let hi = 2.4 * expected + 20.;
    let mut samples = Vec::new();
    let mut used = vec![false; b.tiles.len()];
    for old in a.tiles.iter().filter(|t| t.dy <= 190.) {
        let best = b
            .tiles
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                !used[*i]
                    && t.dy <= 190.
                    && (t.dx - old.dx - shift).abs() <= 25.
                    && (lo..=hi).contains(&(t.dy - old.dy))
            })
            .min_by(|(_, p), (_, q)| {
                (p.dy - old.dy - expected)
                    .abs()
                    .total_cmp(&(q.dy - old.dy - expected).abs())
            });
        if let Some((i, t)) = best {
            used[i] = true;
            samples.push(t.dy - old.dy);
        }
    }
    if samples.is_empty() {
        let range = lo..=hi.min(260.);
        for side in [-1, 1] {
            if let Some(old) = a
                .branches
                .iter()
                .filter(|t| t.side == side && t.dy < -40.)
                .max_by(|p, q| p.dy.total_cmp(&q.dy))
            {
                if let Some(d) = b
                    .branches
                    .iter()
                    .filter(|t| t.side == side)
                    .map(|t| t.dy - old.dy)
                    .min_by(|p, q| (p - expected).abs().total_cmp(&(q - expected).abs()))
                    .filter(|d| range.contains(d))
                {
                    samples.push(d)
                }
            }
        }
        let d = (a.ahead - b.ahead) as f64;
        if a.end && b.end && range.contains(&d) {
            samples.push(d)
        }
    }
    if samples.is_empty() {
        return None;
    }
    samples.sort_by(f64::total_cmp);
    Some((samples[samples.len() / 2] + samples[(samples.len() - 1) / 2]) * 0.5)
}
impl Track {
    pub(super) fn remembered(&self, dx: f64, dy: f64, r: f64) -> bool {
        self.done.iter().any(|t| (t.dx - dx).hypot(t.dy - dy) <= r)
    }
}
