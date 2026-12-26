//! Fish travel in the 1280 × 720 reference view. The observer subtracts
//! camera motion before passing the displacement to this filter.
type Vector = (f64, f64);
const MOVING: f64 = 26.;
const CAPACITY: usize = 5;
const WINDOW: f64 = 0.60;

fn dot(a: Vector, b: Vector) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

#[derive(Clone, Copy, Default)]
pub struct Swim {
    pub velocity: Vector,
    pub samples: u32,
    /// Consecutive displacements against the heading before the first turn.
    pub reversal: Option<(u32, Vector)>,
    pub turned: bool,
}

impl Swim {
    pub fn speed(self) -> f64 {
        self.velocity.0.hypot(self.velocity.1)
    }

    pub fn moving(self) -> bool {
        self.samples >= 2 && self.speed() >= MOVING
    }

    /// Only call on a frame with a current match. Lead by one ordinary
    /// correction interval, capped at 28 reference pixels along the path.
    pub fn lead(self) -> Vector {
        if !self.moving() {
            return (0., 0.);
        }
        let horizon = 0.30_f64.min(28. / self.speed());
        (self.velocity.0 * horizon, self.velocity.1 * horizon)
    }
}

#[derive(Default)]
pub struct FishMotion {
    swim: Swim,
    history: [(Vector, f64); CAPACITY],
    len: usize,
}

impl FishMotion {
    /// Restore the short window when an adapter uses immutable snapshots.
    pub fn restore(swim: Swim, samples: impl IntoIterator<Item = (Vector, f64)>) -> Self {
        let mut track = Self {
            swim,
            ..Self::default()
        };
        for (v, t) in samples {
            track.push(v, t);
        }
        track
    }

    pub fn history(&self) -> &[(Vector, f64)] {
        &self.history[..self.len]
    }

    fn push(&mut self, v: Vector, now: f64) {
        if self.len == CAPACITY {
            self.history.rotate_left(1);
            self.len -= 1;
        }
        self.history[self.len] = (v, now);
        self.len += 1;
    }

    fn median(&self, component: impl Fn(Vector) -> f64) -> f64 {
        let mut values = [0.; CAPACITY];
        for (out, &(v, _)) in values.iter_mut().zip(self.history()) {
            *out = component(v);
        }
        values[..self.len].sort_unstable_by(f64::total_cmp);
        (values[(self.len - 1) / 2] + values[self.len / 2]) * 0.5
    }

    /// A missing displacement represents initial synchronization or a
    /// change of identity. A previously confirmed turn belongs to the cast
    /// and survives a bad observation until the caller resets the track.
    pub fn observe(&mut self, now: f64, dt: f64, displacement: Option<Vector>) -> Swim {
        let old = self.swim;
        let Some((v, speed)) = displacement
            .filter(|_| (0.04..=WINDOW).contains(&dt))
            .map(|(x, y)| (x / dt, y / dt))
            .map(|v| (v, v.0.hypot(v.1)))
            .filter(|&(_, speed)| speed > 0. && speed <= 220.)
        else {
            self.len = 0;
            self.swim = Swim {
                turned: old.turned,
                ..Swim::default()
            };
            return self.swim;
        };

        let was_fast = old.speed() >= MOVING;
        let reversal = old
            .reversal
            .or_else(|| (old.samples > 0 && was_fast).then_some((0, old.velocity)))
            .filter(|&(_, reference)| dot(reference, v) < 0.)
            .map(|(n, reference)| (n.saturating_add(1), reference));
        let continues =
            old.samples > 0 && was_fast == (speed >= MOVING) && dot(old.velocity, v) > 0.;
        if continues {
            let expired = self.history().partition_point(|&(_, t)| now - t > WINDOW);
            self.history.copy_within(expired..self.len, 0);
            self.len -= expired;
        } else {
            self.len = 0;
        }
        self.push(v, now);
        self.swim = Swim {
            velocity: (self.median(|v| v.0), self.median(|v| v.1)),
            samples: if continues {
                old.samples.saturating_add(1)
            } else {
                1
            },
            reversal,
            turned: old.turned || reversal.is_some_and(|(n, _)| n >= 2),
        };
        self.swim
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_an_outlier_then_require_two_swims_against_the_original_heading() {
        let mut track = FishMotion::default();
        let mut tick = |i, x| track.observe(f64::from(i) / 10., 0.1, Some((x, 0.)));
        assert_eq!(tick(1, 8.).lead(), (0., 0.));
        assert_eq!(tick(2, 8.).lead(), (24., 0.));
        assert_eq!(tick(3, 20.).lead(), (24., 0.));
        assert!(!tick(4, -10.).turned);
        let turn = tick(5, -10.);
        assert!(turn.turned);
        assert!((turn.lead().0 + 28.).abs() < 1e-12);
        let lost = track.observe(1.2, 0.7, Some((4., 0.)));
        assert!(lost.turned && !lost.moving() && track.history().is_empty());
    }

    #[test]
    fn time_and_count_limit_independent_axes() {
        let mut track = FishMotion::default();
        for i in 1..=7 {
            track.observe(f64::from(i) * 0.0625, 0.0625, Some((f64::from(i), 1.)));
        }
        assert_eq!(track.history().len(), 5);
        let swim = track.observe(1., 0.5625, Some((45., 18.)));
        assert_eq!(track.history().len(), 2);
        assert_eq!(swim.velocity, (96., 24.));
        assert_eq!(track.observe(1.1, 0.1, None).samples, 0);
    }
}
