//! Coastal navigation. Vectors use screen axes, positive right and down.
//! The host supplies observations only after movement has settled.
#[derive(Clone, Copy)]
pub struct Shore {
    pub normal: [f32; 2],
    /// Closest water as a fraction of visible height.
    pub distance: f32,
    pub pier: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Intent {
    Observe,
    Walk { direction: [f32; 2], short: bool },
    FaceSea(f32),
    Cast([f32; 2]),
    LostCoast,
    Blocked,
    NotReady,
}

/// Two observations in the same normalized viewport. A different candidate
/// starts a fresh pair. The caller decides how many missed frames to tolerate.
#[derive(Default)]
pub struct TargetLock {
    pending: Option<[f32; 2]>,
    missed: bool,
}

impl TargetLock {
    const RADIUS: f32 = 0.12;

    /// Keep the previous sighting when two equally good targets trade rank.
    /// When nothing matches, restart from the adapter's preferred candidate.
    pub fn select<T>(&self, mut candidates: impl Iterator<Item = (T, [f32; 2])>) -> Option<T> {
        let (first, point) = candidates.next()?;
        let Some([x, y]) = self.pending else {
            return Some(first);
        };
        let distance = |[a, b]: [f32; 2]| (x - a).hypot(y - b);
        let mut best = first;
        let mut radius = distance(point).min(Self::RADIUS);
        for (candidate, point) in candidates {
            let d = distance(point);
            if d < radius {
                radius = d;
                best = candidate;
            }
        }
        Some(best)
    }

    pub fn observe(&mut self, point: [f32; 2]) -> bool {
        self.missed = false;
        if self
            .pending
            .take()
            .is_some_and(|old| (point[0] - old[0]).hypot(point[1] - old[1]) < Self::RADIUS)
        {
            return true;
        }
        self.pending = Some(point);
        false
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn miss(&mut self) {
        if self.missed {
            self.reset();
        } else {
            self.missed = self.pending();
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Default)]
pub struct Patrol {
    reverse: bool,
    recovering: bool,
    misses: u8,
    turns: u8,
    target: TargetLock,
    leave_spot: bool,
}

impl Patrol {
    pub(crate) fn sightings(&self) -> &TargetLock {
        &self.target
    }

    pub fn next(
        &mut self,
        ready: bool,
        shore: Option<Shore>,
        fish: Option<[f32; 2]>,
        stalled: bool,
    ) -> Intent {
        use Intent::*;
        if !ready {
            self.target.reset();
            return NotReady;
        }
        let Some(shore) = shore else {
            self.target.reset();
            self.misses = self.misses.saturating_add(1);
            return if self.misses < 3 { Observe } else { LostCoast };
        };
        self.misses = 0;
        let [x, y] = shore.normal;
        let angle = x.atan2(-y).to_degrees();
        if angle.abs() > 42. {
            self.target.reset();
            self.turns = self.turns.saturating_add(1);
            return if self.turns > 4 {
                Blocked
            } else {
                FaceSea(angle.clamp(-70., 70.))
            };
        }
        self.turns = 0;
        if fish.is_none() && !stalled && !shore.pier && self.target.pending() {
            self.target.miss();
            if self.target.pending() {
                return Observe;
            }
        }
        if !self.leave_spot
            && let Some(point) = fish
        {
            if self.target.observe(point) {
                self.leave_spot = true;
                return Cast(point);
            }
            return Observe;
        }
        self.target.reset();
        if stalled || shore.pier {
            if self.recovering {
                return Blocked;
            }
            self.reverse = !self.reverse;
            self.recovering = true;
        } else {
            self.recovering = false;
        }
        self.leave_spot = false;
        let side = if self.reverse { -1. } else { 1. };
        // Move along the tangent with a bounded correction towards the water.
        let correction = if self.recovering {
            -0.42
        } else {
            ((shore.distance - 0.15) * 4.).clamp(-0.48, 1.)
        };
        Walk {
            direction: [side * y + x * correction, -side * x + y * correction],
            short: self.recovering || shore.distance > 0.32 || fish.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Intent::*, *};
    #[test]
    fn switching_targets_restarts_confirmation_even_after_a_grace_frame() {
        let mut lock = TargetLock::default();
        assert!(!lock.observe([0.2, 0.4]));
        lock.miss();
        assert!(!lock.observe([0.7, 0.4]));
        lock.miss();
        assert!(lock.observe([0.72, 0.41]));
        assert!(!lock.pending());
        assert!(!lock.observe([0.7, 0.4]));
        lock.miss();
        lock.miss();
        assert!(!lock.observe([0.7, 0.4]));
        lock.reset();
        assert!(!lock.pending());
    }

    fn coast() -> Option<Shore> {
        Some(Shore {
            normal: [0., -1.],
            distance: 0.15,
            pier: false,
        })
    }

    #[test]
    fn tolerate_one_missing_detection_only_while_stationary() {
        let mut p = Patrol::default();
        let fish = Some([0.5, 0.2]);
        assert_eq!(p.next(true, coast(), fish, false), Observe);
        assert_eq!(p.next(true, coast(), None, false), Observe);
        assert_eq!(p.next(true, coast(), fish, false), Cast([0.5, 0.2]));
        assert!(matches!(p.next(true, coast(), fish, false), Walk { .. }));
        assert_eq!(p.next(true, coast(), fish, false), Observe);
        assert_eq!(p.next(true, coast(), None, false), Observe);
        assert!(matches!(p.next(true, coast(), None, false), Walk { .. }));
        assert_eq!(p.next(true, coast(), fish, false), Observe);
        assert!(matches!(
            p.next(true, coast(), None, true),
            Walk { short: true, .. }
        ));
        assert_eq!(p.next(true, coast(), fish, false), Observe);
    }

    #[test]
    fn patrol_verifies_a_target_then_moves_off_before_recasting() {
        let mut p = Patrol::default();
        let fish = Some([0.5, 0.2]);
        assert_eq!(
            p.next(true, coast(), None, false),
            Walk {
                direction: [-1., 0.],
                short: false
            }
        );
        assert_eq!(p.next(true, coast(), fish, false), Observe);
        assert_eq!(p.next(true, coast(), fish, false), Cast([0.5, 0.2]));
        assert!(matches!(p.next(true, coast(), fish, false), Walk { .. }));
        assert_eq!(p.next(true, coast(), fish, false), Observe);
        assert_eq!(p.next(false, coast(), fish, false), NotReady);
    }

    #[test]
    fn lost_shore_and_repeated_stall_stop_instead_of_walking_blind() {
        let mut p = Patrol::default();
        for _ in 0..2 {
            assert_eq!(p.next(true, None, None, false), Observe);
        }
        assert_eq!(p.next(true, None, None, false), LostCoast);
        assert!(matches!(p.next(true,coast(),None,true),Walk{direction:[x,_],..} if x>0.));
        assert_eq!(p.next(true, coast(), None, true), Blocked);
    }
}
