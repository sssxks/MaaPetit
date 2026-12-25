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

#[derive(Default)]
pub struct Patrol {
    reverse: bool,
    recovering: bool,
    misses: u8,
    turns: u8,
    target: Option<[f32; 2]>,
    leave_spot: bool,
}

impl Patrol {
    pub fn next(
        &mut self,
        ready: bool,
        shore: Option<Shore>,
        fish: Option<[f32; 2]>,
        stalled: bool,
    ) -> Intent {
        use Intent::*;
        let previous = self.target.take();
        if !ready {
            return NotReady;
        }
        let Some(shore) = shore else {
            self.misses = self.misses.saturating_add(1);
            return if self.misses < 3 { Observe } else { LostCoast };
        };
        self.misses = 0;
        let [x, y] = shore.normal;
        let angle = x.atan2(-y).to_degrees();
        if angle.abs() > 42. {
            self.turns = self.turns.saturating_add(1);
            return if self.turns > 4 {
                Blocked
            } else {
                FaceSea(angle.clamp(-70., 70.))
            };
        }
        self.turns = 0;
        if !self.leave_spot
            && let Some(point) = fish
        {
            if let Some(old) = previous
                && (point[0] - old[0]).hypot(point[1] - old[1]) < 0.12
            {
                self.leave_spot = true;
                return Cast(point);
            }
            self.target = Some(point);
            return Observe;
        }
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
    fn coast() -> Option<Shore> {
        Some(Shore {
            normal: [0., -1.],
            distance: 0.15,
            pier: false,
        })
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
        assert_eq!(p.next(true, coast(), fish, false), Cast(fish.unwrap()));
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
