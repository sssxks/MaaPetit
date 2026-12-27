use super::*;
#[derive(Default, Clone, Copy, Debug, serde::Serialize)]
pub(super) struct Pulse {
    pub x: i32,
    pub y: i32,
    pub dx: i32,
    pub dy: i32,
    pub ms: i32,
}
fn split(x: i32, y: i32) -> Vec<Pulse> {
    let total = x.abs().max(y.abs());
    let n = (total + 159) / 160;
    let edge = |i: i32| (i as f64 * total as f64 / n as f64).round_ties_even() as i32;
    (0..n)
        .map(|i| {
            let (a, b) = (edge(i), edge(i + 1));
            let part = |v: i32| {
                ((b * v) as f64 / total as f64).round_ties_even() as i32
                    - ((a * v) as f64 / total as f64).round_ties_even() as i32
            };
            Pulse {
                x: part(x),
                y: part(y),
                ms: b - a,
                ..Pulse::default()
            }
        })
        .collect()
}
pub(super) fn movement(at: Point, goal: Point, heading: i32) -> Result<Vec<Pulse>> {
    let (x, y) = (
        (goal.0 - at.0) * heading as f64,
        (at.1 - goal.1) * heading as f64,
    );
    if x.abs() > 40. || y.abs() > 54. || !matches!(heading, -1 | 1) {
        return Err("偏离相邻树位，暂停重新定位");
    }
    let d = (2f64.sqrt() - 1.) * x.abs().min(y.abs());
    let duration = |v: f64| {
        if v.abs() < 1.5 {
            0
        } else {
            ((v.abs() + d) * 25.).copysign(v).round_ties_even() as i32
        }
    };
    Ok(split(duration(x), duration(y)))
}
pub(super) fn face(t: Tree, at: Point, heading: i32, approaching: bool) -> Vec<Pulse> {
    let ms = ((t.center.0 - at.0).abs() * 23. - if approaching { 65. } else { 20. })
        .clamp(90., 385.)
        .round_ties_even() as i32;
    split(ms * t.side * heading, 0)
}
struct Sample {
    dx: f64,
    dy: f64,
    yaw: f64,
    gain: f64,
}
#[derive(Default)]
pub(super) struct History {
    samples: Vec<Sample>,
    overshoots: u32,
}
impl History {
    pub fn clear(&mut self) {
        self.samples.clear();
    }
    pub fn record(&mut self, a: Point, goal: Point, b: Point, steps: &[Pulse], heading: i32) {
        if !steps.iter().any(|p| p.dx != 0 || p.dy != 0) {
            let (mut x, mut y) = (0., 0.);
            for p in steps {
                let d = p.x.abs().min(p.y.abs()) as f64 * (1. - 0.5f64.sqrt());
                x += p.x as f64 - d.copysign(p.x as f64);
                y -= p.y as f64 - d.copysign(p.y as f64);
            }
            x *= heading as f64 / 25.;
            y *= heading as f64 / 25.;
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let gain = a.dist(b) / x.hypot(y);
            let yaw = (dy * x - dx * y).atan2(dx * x + dy * y);
            if x.hypot(y) >= 15.
                && a.dist(b) >= 12.
                && (0.65..=1.45).contains(&gain)
                && yaw.abs() <= 24f64.to_radians()
            {
                if self.samples.len() == 6 {
                    self.samples.remove(0);
                }
                self.samples.push(Sample {
                    dx: dx.abs(),
                    dy: dy.abs(),
                    yaw,
                    gain,
                });
            }
        }
        let d = a.dist(goal);
        if d >= 15. {
            let beyond = ((goal.0 - a.0) * (b.0 - goal.0) + (goal.1 - a.1) * (b.1 - goal.1)) / d;
            self.overshoots = if beyond > 5f64.max(0.18 * d) {
                self.overshoots + 1
            } else {
                0
            };
            if self.overshoots >= 2 {
                self.clear();
                self.overshoots = 0;
            }
        }
    }
    fn gain(&self, horizontal: bool) -> f64 {
        let mut samples = self
            .samples
            .iter()
            .rev()
            .filter(|s| {
                let (a, b) = if horizontal {
                    (s.dx, s.dy)
                } else {
                    (s.dy, s.dx)
                };
                a >= 15. && a >= 2. * b
            })
            .map(|s| s.gain);
        if let (Some(a), Some(b)) = (samples.next(), samples.next()) {
            if a.max(b) <= 1.18 * a.min(b) {
                return ((a + b) * 0.5).clamp(0.86, 1.2);
            }
        }
        1.
    }
    pub fn correct(&self, at: Point, goal: Point) -> Point {
        if self.samples.is_empty() || at.dist(goal) < 8. {
            return goal;
        }
        let mut angles: Vec<_> = self.samples.iter().map(|s| s.yaw).collect();
        angles.sort_by(f64::total_cmp);
        let n = angles.len();
        let yaw = (angles[(n - 1) / 2] + angles[n / 2]) * 0.5 * (n as f64 / 3.).min(1.);
        let (x, y) = (goal.0 - at.0, goal.1 - at.1);
        let (s, c) = yaw.sin_cos();
        let (dx, dy) = (
            (x * c + y * s) / self.gain(true),
            (y * c - x * s) / self.gain(false),
        );
        if dx.abs() > 40. || dy.abs() > 54. {
            goal
        } else {
            Point(at.0 + dx, at.1 + dy)
        }
    }
}
