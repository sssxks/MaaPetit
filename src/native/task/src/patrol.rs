//! Coastal navigation. Vectors use screen axes, positive right and down.
//! Stream observations while walking. Stop and wait for the view to settle
//! before confirming a target or observing the result of a camera turn.
#[derive(Clone, Copy)]
pub struct Shore {
    pub normal: [f32; 2],
    /// Closest water as a fraction of visible height.
    pub distance: f32,
    /// Positive on the left when facing the sea. Zero if the side is unknown.
    pub pier_offset: Option<f32>,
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

/// The local boundary of an obstruction, even if it hides open water.
#[derive(Clone, Copy)]
pub struct PierEdge {
    pub normal: [f32; 2],
    pub distance: f32,
}

#[derive(Default)]
pub struct Patrol {
    detour_start: Option<u64>,
    circle: bool,
    pub(crate) moving_camera: bool,
    reverse: bool,
    recovering: bool,
    misses: u8,
    turns: u8,
    target: TargetLock,
    leave_spot: bool,
}

impl Patrol {
    pub fn island() -> Self {
        Self {
            circle: true,
            ..Self::default()
        }
    }

    pub(crate) fn relocated(&mut self) {
        *self = Self {
            circle: self.circle,
            moving_camera: self.moving_camera,
            ..Self::default()
        };
    }

    pub(crate) fn detouring(&self) -> bool {
        self.detour_start.is_some()
    }

    pub(crate) fn sightings(&self) -> &TargetLock {
        &self.target
    }

    /// Keep the ramp to our right, following its contour around the landward
    /// end. The broad ocean centroid can point straight through it. Require a
    /// fresh edge every step and stop if there is no exit or no progress.
    pub(crate) fn skirt_pier(
        &mut self,
        now: u64,
        edge: Option<PierEdge>,
        stalled: bool,
    ) -> Option<Intent> {
        let Some(edge) = edge.filter(|_| self.circle) else {
            self.detour_start = None;
            return None;
        };
        let start = self.detour_start.get_or_insert(now);
        if now.saturating_sub(*start) >= 12000 || (self.recovering && stalled) {
            return Some(Intent::Blocked);
        }
        self.recovering = stalled;
        self.target.reset();
        self.leave_spot = false;
        self.misses = 0;
        self.turns = 0;
        let [x, y] = edge.normal;
        let correction = if stalled {
            -1.
        } else {
            ((edge.distance - 0.16) * 6.).clamp(-0.85, 0.85)
        };
        Some(Intent::Walk {
            direction: [y + x * correction, -x + y * correction],
            short: stalled,
        })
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
            // A pier can hide the open water. Look along the direction of
            // travel, without moving the avatar on an unknown shore.
            if self.turns >= 4 {
                return LostCoast;
            }
            if self.misses < 3 {
                return Observe;
            }
            self.misses = 1;
            self.turns += 1;
            return FaceSea(if self.reverse { 70. } else { -70. });
        };
        self.misses = 0;
        let [x, y] = shore.normal;
        let angle = x.atan2(-y).to_degrees();
        // A host that can steer the camera during a walk can keep following
        // a visible bank through a bend. Stop for steep or distant views.
        let bend = angle.abs() > 42.;
        if bend && (!self.moving_camera || angle.abs() > 60. || shore.distance >= 0.32) {
            self.target.reset();
            self.turns = self.turns.saturating_add(1);
            return if self.turns > 4 {
                Blocked
            } else {
                FaceSea(angle.clamp(-70., 70.))
            };
        }
        self.turns = 0;
        // Keep the rod idle until the new view is suitable for a cast.
        let fish = if bend {
            self.target.reset();
            None
        } else {
            fish
        };
        if fish.is_none() && !stalled && shore.pier_offset.is_none() && self.target.pending() {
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
        let pier_ahead = shore
            .pier_offset
            .is_some_and(|offset| offset.abs() < 0.05 || (offset > 0.) != self.reverse);
        if stalled || (!self.circle && pier_ahead) {
            if self.recovering {
                return Blocked;
            }
            if !self.circle {
                self.reverse = !self.reverse;
            }
            self.recovering = true;
        } else {
            self.recovering = false;
        }
        self.leave_spot = false;
        let side = if self.reverse { -1. } else { 1. };
        // Move along the tangent with a bounded correction towards the water.
        let correction = if self.recovering && self.circle {
            // Step clear of the collision, retaining a forward component.
            // After rounding a ramp we may already be high on the beach.
            // Turning even farther inland would lose the coast entirely.
            if !pier_ahead && shore.distance > 0.23 {
                1.8
            } else {
                -1.8
            }
        } else if self.recovering || (self.circle && pier_ahead) {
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
            pier_offset: None,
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
    fn circle_steers_inland_without_reversing_and_stops_on_repeated_stall() {
        let mut p = Patrol::island();
        let mut s = coast().unwrap();
        s.pier_offset = Some(0.2);
        for stalled in [false, false, true] {
            assert!(
                matches!(p.next(true, Some(s), None, stalled), Walk { direction:[x,y],.. } if x < 0. && y > 0.)
            );
        }
        assert_eq!(p.next(true, Some(s), None, true), Blocked);
    }

    #[test]
    fn recover_towards_open_water_when_already_high_on_the_beach() {
        let mut p = Patrol::island();
        let mut s = coast().unwrap();
        s.normal = [-0.36, -0.933];
        s.distance = 79. / 192.;
        assert!(matches!(p.next(true, Some(s), None, true),
            Walk { direction:[x,y],short:true } if x<0. && y < -1.));
        assert_eq!(p.next(true, Some(s), None, true), Blocked);
    }

    #[test]
    fn island_unsticks_from_shallow_water_by_cutting_across_the_tangent() {
        let mut p = Patrol::island();
        let mut s = coast().unwrap();
        s.normal = [-0.276, -0.961];
        s.distance = 0.078;
        let Walk {
            direction: [x, y],
            short: true,
        } = p.next(true, Some(s), None, true)
        else {
            panic!("expected a short escape")
        };
        assert!(x < 0. && y > 3. * x.abs());
        assert!(
            matches!(p.next(true,coast(),None,false),Walk{direction:[x,_],short:false} if x<0.)
        );
    }

    #[test]
    fn continuous_camera_follows_a_visible_pier_exit_and_waits_to_cast() {
        let mut p = Patrol {
            moving_camera: true,
            ..Patrol::island()
        };
        let mut shore = Shore {
            normal: [-0.72, -0.694],
            distance: 0.18,
            pier_offset: Some(-0.3),
        };
        let step = |p: &mut Patrol, s| p.next(true, Some(s), Some([0.44, 0.35]), false);
        assert!(matches!(
            step(&mut Patrol::island(), shore),
            Intent::FaceSea(_)
        ));
        for _ in 0..12 {
            assert!(matches!(step(&mut p, shore), Intent::Walk { .. }));
        }
        shore.distance = 0.4;
        assert!(matches!(step(&mut p, shore), Intent::FaceSea(_)));
        shore.distance = 0.18;
        shore.normal = [-0.91, -0.415];
        assert!(matches!(step(&mut p, shore), Intent::FaceSea(_)));
    }

    #[test]
    fn leave_the_pier_on_the_same_side_until_it_is_behind_us() {
        for offset in [-0.3, 0.3] {
            let mut p = Patrol::default();
            let mut shore = coast().unwrap();
            shore.pier_offset = Some(offset);
            for _ in 0..3 {
                let Walk {
                    direction: [x, _], ..
                } = p.next(true, Some(shore), None, false)
                else {
                    panic!("expected a walk away from the deck")
                };
                assert!(x * offset > 0.);
            }
        }
    }

    #[test]
    fn round_the_end_of_the_ramp_and_rejoin_the_same_route() {
        let mut p = Patrol::island();
        let edge = |normal| {
            Some(PierEdge {
                normal,
                distance: 0.16,
            })
        };
        for (t, normal, expected) in [
            (0, [-1., 0.], [0., 1.]),
            (1600, [0., -1.], [-1., 0.]),
            (3200, [1., 0.], [0., -1.]),
        ] {
            assert_eq!(
                p.skirt_pier(t, edge(normal), false),
                Some(Walk {
                    direction: expected,
                    short: false
                })
            );
        }
        assert!(p.skirt_pier(4100, None, false).is_none());
        assert!(matches!(p.next(true,coast(),None,false),Walk{direction:[x,_],..} if x<0.));
        let deck = edge([-1., 0.]);
        assert!(matches!(
            p.skirt_pier(20000, deck, false),
            Some(Walk { .. })
        ));
        assert_eq!(p.skirt_pier(32000, deck, false), Some(Blocked));
        assert!(Patrol::default().skirt_pier(0, deck, false).is_none());
    }

    #[test]
    fn lost_shore_and_repeated_stall_stop_instead_of_walking_blind() {
        let mut p = Patrol::default();
        for _ in 0..2 {
            assert_eq!(p.next(true, None, None, false), Observe);
        }
        for i in 0..4 {
            assert_eq!(p.next(true, None, None, false), FaceSea(-70.));
            if i < 3 {
                assert_eq!(p.next(true, None, None, false), Observe);
            }
        }
        assert_eq!(p.next(true, None, None, false), LostCoast);
        assert!(matches!(p.next(true,coast(),None,true),Walk{direction:[x,_],..} if x>0.));
        assert_eq!(p.next(true, coast(), None, true), Blocked);
    }
}
