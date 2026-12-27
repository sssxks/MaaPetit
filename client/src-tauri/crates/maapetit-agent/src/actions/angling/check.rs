//! A second viewpoint distinguishes a persistent shadow from moving surf.
//! The last verification frame doubles as the pre-press observation.
use super::{Result, INVALID};
use petit_game::Verify;
use petit_hud::Fish;

pub(super) struct Check {
    stage: Verify,
    center: [f64; 2],
    pub(super) gold: bool,
    yaw: Option<i32>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Step {
    Next(Option<i32>),
    Lock([f32; 2], bool),
    Skip,
}

impl Check {
    pub fn new([x, y]: [f32; 2], gold: bool) -> Self {
        // Detector centers are multiples of a half pixel. Undo the
        // normalized patrol coordinates without moving a radius boundary.
        Self {
            stage: Verify::default(),
            center: [
                (f64::from(x) * 2560.).round() / 2.,
                (f64::from(y) * 1440.).round() / 2.,
            ],
            gold,
            yaw: None,
        }
    }

    pub fn restore(self) -> Option<i32> {
        self.yaw.map(|dx| -dx)
    }

    pub fn delay_ms(&self) -> Result<u64> {
        self.stage.delay_ms().ok_or(INVALID)
    }

    pub fn observe(
        &mut self,
        fish: &[Fish],
        ocean_left: impl FnOnce() -> Option<bool>,
    ) -> Result<Step> {
        let (reach, mut nearest) = self
            .stage
            .search(self.center.into(), self.gold)
            .ok_or(INVALID)?;
        for f in fish.iter().filter(|f| f.gold == self.gold) {
            let [x, y] = f.center();
            if reach.contains(y, (x - 640.).hypot(y - 420.)) {
                nearest.consider((x, y), [x, y]);
            }
        }
        let matched = nearest.finish();
        self.stage.observe(matched.is_some()).map_err(|_| INVALID)?;
        match self.stage {
            Verify::Shift => {
                self.center = matched.ok_or(INVALID)?;
                self.yaw = ocean_left().map(Verify::yaw);
                Ok(if self.yaw.is_some() {
                    Step::Next(self.yaw)
                } else {
                    Step::Skip
                })
            }
            Verify::Recheck => Ok(Step::Next(None)),
            Verify::Accepted => {
                let [x, y] = matched.ok_or(INVALID)?;
                Ok(Step::Lock([x as f32 / 1280., y as f32 / 720.], self.gold))
            }
            Verify::Rejected | Verify::Restore => Ok(Step::Skip),
            Verify::Settle => Err(INVALID),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fish(x: f32, y: f32, gold: bool) -> Fish {
        Fish {
            bounds: [x - 10., y - 5., 20., 10.],
            score: 0.9,
            gold,
        }
    }

    #[test]
    fn preserve_identity_during_a_turn_and_restore_after_a_wave() {
        let mut check = Check::new([640. / 1280., 150. / 720.], true);
        assert_eq!(check.delay_ms(), Ok(150));
        assert_eq!(
            check.observe(&[fish(640., 150., false), fish(735., 150., true)], || Some(
                true
            )),
            Ok(Step::Next(Some(-65)))
        );
        assert_eq!(check.delay_ms(), Ok(120));
        assert_eq!(
            check.observe(&[fish(735., 150., false)], || unreachable!()),
            Ok(Step::Next(None))
        );
        assert_eq!(check.delay_ms(), Ok(100));
        // The limit is relative to the settled position, not the original.
        assert_eq!(
            check.observe(&[fish(885., 150., true)], || unreachable!()),
            Ok(Step::Lock([885. / 1280., 150. / 720.], true))
        );
        assert_eq!(check.restore(), Some(65));
    }

    #[test]
    fn never_cast_on_the_wrong_grade_or_outside_the_current_view() {
        for sighting in [
            fish(640., 150., true),
            fish(640., 124., false),
            fish(736., 150., false),
        ] {
            let mut check = Check::new([0.5, 150. / 720.], false);
            assert_eq!(
                check.observe(&[sighting], || unreachable!()),
                Ok(Step::Skip)
            );
            assert_eq!(check.restore(), None);
        }
        let mut check = Check::new([0.5, 150. / 720.], false);
        assert_eq!(
            check.observe(&[fish(640., 125., false)], || Some(false)),
            Ok(Step::Next(Some(65)))
        );
        assert_eq!(check.observe(&[], || unreachable!()), Ok(Step::Next(None)));
        assert_eq!(
            check.observe(&[fish(640., 114., false)], || unreachable!()),
            Ok(Step::Skip)
        );
        assert_eq!(check.restore(), Some(-65));
    }
}
