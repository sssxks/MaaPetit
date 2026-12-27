//! Associate fish across the camera change when the rod is raised.
use petit_game::{FishMotion, Swim};
use petit_hud::Fish;
use petit_task::Nearest;

#[derive(Default)]
pub(super) struct Track {
    pub(super) point: [f64; 2],
    pub(super) large: bool,
    pub(super) unique: bool,
    pub(super) epoch: i64,
    pub(super) gold: bool,
    seen: Option<f64>,
    missed: u8,
    motion: FishMotion,
    pub(super) swim: Swim,
}

impl Track {
    pub(super) fn lock(&mut self, point: [f64; 2], gold: bool) {
        *self = Self {
            point,
            gold,
            ..Self::default()
        };
    }

    pub(super) fn confirmed(&self) -> bool {
        self.seen.is_some()
    }

    fn nearest(&self, shadows: &[Fish], radius: f64, gold: Option<bool>) -> Option<Fish> {
        let mut nearest = Nearest::new(self.point.into(), radius, gold);
        for &fish in shadows {
            if gold.is_none_or(|g| g == fish.gold) {
                nearest.consider(fish.center().into(), fish);
            }
        }
        nearest.finish()
    }

    // Pre-press observations cannot establish a velocity or consume the
    // first snap on the shifted camera.
    pub(super) fn ready(&mut self, shadows: &[Fish]) -> bool {
        let Some(fish) = self.nearest(shadows, 145., Some(self.gold)) else {
            return false;
        };
        self.point = fish.center();
        true
    }

    pub(super) fn follow(
        &mut self,
        now: f64,
        shadows: &[Fish],
        gold_only: bool,
        [dx, dy]: [f64; 2],
    ) -> bool {
        self.unique = false;
        if dx.hypot(dy) >= 2. {
            self.point[0] += dx;
            self.point[1] += dy;
        }
        let dt = self.seen.map_or(0., |last| now - last);
        let radius = if self.confirmed() {
            (55. + 180. * dt).clamp(75., 145.)
        } else {
            210.
        };
        let mut matched = self.nearest(shadows, radius, Some(self.gold));
        if matched.is_none() && !self.confirmed() {
            self.missed = self.missed.saturating_add(1);
            if self.missed >= 2 {
                let grade = (self.gold || gold_only).then_some(true);
                matched = self.nearest(shadows, 460., grade);
            }
        }
        if matched.is_none() && self.gold && self.confirmed() {
            // The gold rim can disappear underneath the reticle.
            matched = self.nearest(shadows, 55., None);
        }
        let Some(fish) = matched else {
            if gold_only {
                if let Some(flicker) = self.nearest(shadows, 75., None) {
                    self.point = flicker.center();
                    if self.confirmed() {
                        self.seen = Some(now);
                    }
                    self.swim = self.motion.observe(now, dt, None);
                    return true;
                }
            }
            if dt > 0.6 {
                self.swim = self.motion.observe(now, dt, None);
            }
            return false;
        };
        let [x, y] = fish.center();
        let [tx, ty] = self.point;
        let unique = shadows
            .iter()
            .filter(|s| {
                let [u, v] = s.center();
                s.gold == fish.gold && (u - tx).hypot(v - ty) <= radius
            })
            .take(2)
            .count()
            == 1;
        self.unique = unique && (self.gold == fish.gold || !self.confirmed());
        if !self.unique || !self.confirmed() || dt > 0.6 {
            self.epoch += 1;
        }
        let same = self.confirmed() && self.gold == fish.gold && unique;
        self.swim = self
            .motion
            .observe(now, dt, same.then_some((x - tx, y - ty)));
        self.gold |= fish.gold;
        self.point = [x, y];
        self.seen = Some(now);
        self.missed = 0;
        let [_, _, w, h] = fish.bounds.map(|v| f64::from(v).round_ties_even().max(1.));
        self.large |= (w * h * 0.55).round_ties_even() >= 450.;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shadow(x: f32, gold: bool) -> Fish {
        Fish {
            bounds: [x - 20., 280., 40., 40.],
            score: 0.9,
            gold,
        }
    }

    #[test]
    fn a_large_pan_needs_two_observations_and_preserves_the_fish_grade() {
        let mut t = Track::default();
        t.lock([800., 300.], true);
        let fish = [shadow(520., false), shadow(470., true)];
        assert!(!t.follow(0., &fish, true, [0.; 2]));
        assert!(t.follow(0.1, &fish, true, [0.; 2]));
        assert_eq!(t.point, [470., 300.]);
        assert!(t.follow(0.2, &[shadow(481., false)], true, [0.; 2]));
        assert!(t.gold);
        assert_eq!(t.swim.samples, 0);
        assert!(!t.follow(0.3, &[shadow(568., false)], true, [0.; 2]));
    }

    #[test]
    fn subtract_pan_before_predicting_swim_and_reset_on_a_second_plausible_shadow() {
        let mut t = Track::default();
        t.lock([840., 300.], false);
        assert!(t.ready(&[shadow(850., false)]));
        assert!(!t.confirmed());
        for (at, x, pan) in [(0., 650., 0.), (0.1, 619., -40.), (0.2, 650., 22.)] {
            assert!(t.follow(at, &[shadow(x, false)], false, [pan, 0.]));
        }
        assert_eq!(t.swim.samples, 2);
        assert!((t.swim.lead().0 - 27.).abs() < 1e-6);
        assert!(t.follow(
            0.3,
            &[shadow(666., false), shadow(640., false)],
            false,
            [0.; 2]
        ));
        assert_eq!(t.point, [640., 300.]);
        assert_eq!(t.swim.samples, 0);
    }
}
