use super::{
    desktop::{Host, Result},
    lane::part,
    motion::Walk,
    runtime::Run,
    tracking::dist,
    Point,
};
use std::collections::VecDeque;
pub(super) fn wrap(a: f64) -> f64 {
    (a + 180.).rem_euclid(360.) - 180.
}
#[derive(Default)]
pub(super) struct Path {
    pos: Point,
    heading: f64,
    cruise: Option<f64>,
    entry: Option<f64>,
    pub grace: f64,
    last: Option<f64>,
    escape: Option<f64>,
    samples: VecDeque<(f64, Point)>,
    obstacles: VecDeque<(f64, Point, Option<i8>)>,
}
impl Path {
    pub fn turn(&mut self, angle: f64) {
        self.heading = wrap(self.heading + angle)
    }
    pub fn step(&mut self, keys: Walk, now: f64) {
        if let Some(t) = self.last.replace(now) {
            let dt = (now - t).clamp(0., 0.6);
            if dt <= 0.0001 {
                return;
            }
            if keys != Walk::STOP {
                let theta =
                    self.heading.to_radians() + (keys.side as f64).atan2(keys.forward as f64);
                self.pos.0 += theta.sin() * dt;
                self.pos.1 += theta.cos() * dt
            }
        }
        if self.samples.len() >= 360 {
            self.samples.pop_front();
        }
        self.samples.push_back((now, self.pos));
        self.prune(now)
    }
    fn prune(&mut self, t: f64) {
        while self.obstacles.front().is_some_and(|o| o.0 < t - 45.) {
            self.obstacles.pop_front();
        }
    }
    pub fn cruising(&mut self) {
        self.cruise = Some(
            self.cruise
                .map_or(self.heading, |v| wrap(v + 0.25 * self.offset())),
        )
    }
    pub fn offset(&self) -> f64 {
        self.cruise.map_or(0., |a| wrap(self.heading - a))
    }
    pub fn begin(&mut self) {
        self.entry = Some(self.cruise.unwrap_or(self.heading))
    }
    pub fn rejoin(&self) -> Option<f64> {
        self.entry
            .or(self.cruise)
            .map(|v| wrap(v - self.heading).clamp(-110., 110.))
    }
    pub fn finish(&mut self, t: f64) {
        self.entry = None;
        self.grace = self.grace.max(t + 3.);
        self.mark(t, None)
    }
    pub fn mark(&mut self, now: f64, side: Option<i8>) {
        self.prune(now);
        let (x, y) = self.heading.to_radians().sin_cos();
        if self.obstacles.len() >= 48 {
            self.obstacles.pop_front();
        }
        self.obstacles
            .push_back((now, (self.pos.0 + x * 1.4, self.pos.1 + y * 1.4), side))
    }
    pub fn committed(&self) -> Option<i8> {
        self.obstacles
            .iter()
            .rev()
            .find_map(|o| o.2.filter(|_| dist(o.1, self.pos) <= 3.2))
    }
    pub fn trapped(&self, now: f64) -> bool {
        if self.escape.is_some_and(|t| now - t < 6.5) {
            return false;
        }
        if self
            .obstacles
            .iter()
            .filter(|o| now - o.0 <= 12. && dist(self.pos, o.1) <= 3.2)
            .count()
            >= 3
        {
            return true;
        }
        let mut recent = self.samples.iter().filter(|s| now - s.0 <= 10.);
        let Some(first) = recent.next() else {
            return false;
        };
        let mut prev = first;
        let mut walked = 0.;
        let mut n = 1;
        for s in recent {
            n += 1;
            walked += dist(s.1, prev.1);
            prev = s
        }
        n >= 6 && prev.0 - first.0 >= 5. && walked >= 4.8 && dist(first.1, prev.1) < 1.9
    }
    pub fn escaped(&mut self, t: f64) {
        self.escape = Some(t);
        self.grace = self.grace.max(t + 3.);
        self.obstacles.retain(|o| dist(o.1, self.pos) > 3.5)
    }
}
#[derive(Default)]
pub(super) struct Heading {
    budget: u8,
    opposite: u8,
    aligned: u32,
    latched: bool,
    last: Option<f64>,
    patrol: f64,
}
impl Heading {
    pub fn arm(&mut self) {
        self.budget = 6;
        self.opposite = 0
    }
    pub fn reversed(&mut self, m: &[u8], side: i8, inferred: i8, now: f64) -> bool {
        if side == 0 {
            return false;
        }
        let post = self.budget > 0;
        self.budget = self.budget.saturating_sub(1);
        if inferred == side {
            self.aligned += 1;
            if self.aligned >= 6 {
                self.latched = false
            }
            self.budget = 0;
            self.opposite = 0;
            return false;
        }
        self.aligned = 0;
        let x = if inferred == 1 { 0 } else { 160 };
        if inferred == 0
            || self.latched
            || self.last.is_some_and(|t| now - t < 12.)
            || part(m, [x, 96, x + 160, 192], |v| v == 3) < 0.16
        {
            self.opposite = 0;
            return false;
        }
        self.opposite += 1;
        if self.opposite < if post { 4 } else { 8 } {
            return false;
        }
        self.budget = 0;
        self.opposite = 0;
        self.latched = true;
        self.last = Some(now);
        true
    }
}
impl<H: Host> Run<H> {
    pub fn patrol_turn(&mut self, dx: i32) -> Result {
        self.camera(dx, 0)?;
        self.heading.patrol += dx as f64 / 8.;
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct Steering {
    ema: Option<f64>,
    previous: f64,
}
impl Steering {
    pub fn yaw(&mut self, angle: f64, pivot: bool) -> i32 {
        let v = if pivot {
            angle
        } else {
            self.ema.map_or(angle, |e| 0.35 * angle + 0.65 * e)
        };
        self.ema = Some(v);
        let flip = v * self.previous < 0.;
        self.previous = v;
        let (gain, cap) = if pivot {
            if v.abs() <= 3. {
                return 0;
            }
            (
                (if v.abs() < 20. { 0.58 } else { 0.72 }) * if flip { 0.45 } else { 1. },
                10.,
            )
        } else {
            if v.abs() <= 6. {
                return 0;
            }
            (0.28 * if flip && v.abs() < 25. { 0.55 } else { 1. }, 5.)
        };
        ((v * gain).clamp(-cap, cap) * 8.).round_ties_even() as i32
    }
}
#[cfg(test)]
#[test]
fn repeated_hits_expire_and_escape_requires_cooldown() {
    let mut p = Path::default();
    for t in 0..3 {
        p.mark(t as f64, Some(-1))
    }
    assert!(p.trapped(3.));
    p.escaped(3.);
    assert_eq!(p.committed(), None);
    for t in 4..7 {
        p.mark(t as f64, Some(1))
    }
    assert!(!p.trapped(9.49));
    assert!(p.trapped(9.5));
    assert!(!p.trapped(18.1))
}
