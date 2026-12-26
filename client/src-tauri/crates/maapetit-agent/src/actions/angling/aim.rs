//! Keep the cast tied to the confirmed fish as the camera changes on press.
mod feedback;
mod sensitivity;
mod track;

use feedback::{Feedback, Input, Response, Sample};
use petit_game::{AimCamera, Correction, FlickObservation, ReticleControl};
use petit_hud::{Fish, ReticleCandidate, ReticleState};
use sensitivity::{Adaptation, Move, Sensitivity};
use track::Track;

#[derive(Default)]
pub(super) struct Aim {
    target: Track,
    camera: AimCamera,
    gains: Sensitivity,
    previous: Option<Input>,
    adaptation: Adaptation,
    response: Response,
    flick: bool,
    first: bool,
    seen_ring: bool,
    deadline: u64,
    frame: i64,
    captured_at: f64,
}

#[derive(PartialEq, Debug)]
pub(super) enum Step {
    Observe(u64),
    Adjust([i32; 2]),
    Release,
}

impl Aim {
    pub fn new(flick: bool) -> Self {
        Self {
            flick,
            ..Self::default()
        }
    }

    pub fn lock(&mut self, [x, y]: [f32; 2], gold: bool) {
        self.camera.reset();
        self.target
            .lock([f64::from(x) * 1280., f64::from(y) * 720.], gold);
        self.previous = None;
        self.seen_ring = false;
        self.frame = 0;
        self.gains.start(self.adaptation.start(self.flick));
        self.first = self.flick && self.adaptation.allow_direct();
    }

    pub fn pressed(&mut self, now: u64) -> u64 {
        self.deadline = now.saturating_add(7000);
        if self.flick {
            160
        } else {
            250
        }
    }

    pub fn sent(&mut self, now: u64) -> u64 {
        self.response.sent(now);
        if self.previous.as_ref().is_some_and(|p| p.motion.direct) {
            95
        } else if self.flick {
            50
        } else {
            65
        }
    }

    pub fn finish(&mut self, success: bool) {
        self.gains.finish(&mut self.adaptation, success);
    }

    pub fn follow(
        &mut self,
        now: f64,
        shadows: &[Fish],
        gold_only: bool,
        held_view: Option<&[u8]>,
    ) -> bool {
        let Some(pixels) = held_view else {
            return self.target.ready(shadows);
        };
        self.frame += 1;
        self.captured_at = now;
        self.camera.observe(pixels);
        self.target
            .follow(now, shadows, gold_only, self.camera.consume_fish_shift())
    }

    pub fn opening(&self, now: u64) -> bool {
        !self.seen_ring && self.deadline.saturating_sub(now) > 5500
    }

    pub fn guide(&mut self, ring: ReticleCandidate, visible: bool, now: u64, view: &[u8]) -> Step {
        self.seen_ring = true;
        let [x, y] = self.target.point;
        let (u, v) = (f64::from(ring.cx), f64::from(ring.cy));
        let distance = (x - u).hypot(y - v);
        let hit = ring.state == ReticleState::Hit;
        let reading = FlickObservation {
            frame_id: self.frame,
            captured_at: self.captured_at,
            track_epoch: self.target.epoch,
            reticle_xy: [u, v],
            fish_xy: [x, y],
            red: ring.state == ReticleState::Red,
            association_valid: visible && self.target.unique,
        };
        // Observe the response before processing a solid lock. Single-step
        // hits would otherwise never teach the next cast its sensitivity.
        if let Some(input) = &self.previous {
            let learn = if self.flick {
                let sample = Sample {
                    now,
                    view,
                    ring: [u, v],
                    hit,
                    camera: &self.camera,
                };
                match self
                    .response
                    .observe(input, self.gains.control.gains, sample)
                {
                    Feedback::Wait(delay) => return Step::Observe(delay),
                    Feedback::Settled {
                        learn,
                        clamped,
                        overshot,
                    } => {
                        if input.motion.direct {
                            self.adaptation.record(overshot);
                        }
                        learn && !clamped
                    }
                }
            } else {
                true
            };
            if learn {
                self.gains.settle(input, &reading, self.camera.move_shift());
            }
            self.previous = None;
        }

        if hit && distance < 40. {
            return Step::Release;
        }
        if !visible {
            return Step::Adjust([0, 0]);
        }
        let remaining = self.deadline.saturating_sub(now);
        self.gains.control.chunks = (1 + remaining.saturating_sub(120) / 12)
            .min(u64::from(ReticleControl::MAX_CHUNKS)) as u8;
        let direct = std::mem::take(&mut self.first) && self.target.confirmed() && distance > 75.;
        let (lx, ly) = if !direct && ring.state == ReticleState::Miss {
            self.target.swim.lead()
        } else {
            (0., 0.)
        };
        let aim = [x + lx, y + ly];
        let correction = if direct {
            self.adaptation.direct()
        } else {
            Correction::Track
        };
        let sent = self.gains.approach(&reading, aim, distance, correction);
        if sent != [0; 2] {
            let step = Move {
                sent,
                aim,
                direct,
                probing: false,
            };
            self.previous = Some(self.gains.record(reading, step, self.target.swim));
            self.camera.mark_move_origin();
        }
        Step::Adjust(sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_game::GainObservation;
    #[test]
    fn follow_ring_with_bounded_steps_and_reject_unrelated_hits() {
        let mut aim = Aim::default();
        aim.lock([0.5, 0.5], false);
        let ring = |cx, cy, state| ReticleCandidate {
            cx,
            cy,
            state,
            score: 0.95,
        };
        use ReticleState::*;
        assert_eq!(
            aim.guide(ring(400, 600, Hit), true, 1000, &[]),
            Step::Adjust([320, -210])
        );
        assert_eq!(
            aim.guide(ring(520, 460, Miss), false, 1000, &[]),
            Step::Adjust([0, 0])
        );
        assert_eq!(
            aim.guide(ring(640, 360, Red), true, 1000, &[]),
            Step::Adjust([0, 0])
        );
        assert_eq!(
            aim.guide(ring(640, 360, Miss), true, 1000, &[]),
            Step::Adjust([0, 0])
        );
        assert_eq!(
            aim.guide(ring(637, 361, Hit), false, 1000, &[]),
            Step::Release
        );
    }
    #[test]
    fn gain_ignores_reverse_motion_and_small_samples() {
        let mut sensitivity = Sensitivity::default();
        for (travel, expected) in [(-40, 160), (2, 160), (40, 178)] {
            sensitivity.observe(GainObservation {
                sent: [160, 0],
                travel: [travel, 0],
                flick: false,
                direct: false,
                red: false,
            });
            // 45% weight for a real observation, as in the Python servo.
            assert_eq!(
                (50. * sensitivity.control.gains[0]).round_ties_even() as i32,
                expected
            );
            assert_eq!(sensitivity.control.gains[1], 3.2);
        }
    }

    #[test]
    fn approach_matches_python_step_boundaries() {
        use ReticleState::{Miss, Red};
        // _ReticleServo.approach_move with a locked camera and default gains.
        for (state, calibrated, dx, expected) in [
            (Miss, false, 75, 132),
            (Miss, false, 76, 165),
            (Red, false, -150, -360),
            (Red, true, -150, -380),
            (Red, true, 75, 204),
            (Red, true, 76, 214),
            (Red, true, 151, 445),
        ] {
            let mut aim = Aim::default();
            aim.gains.control.calibrated = calibrated;
            aim.lock([0.5, 0.5], false);
            let ring = ReticleCandidate {
                cx: 640 - dx,
                cy: 360,
                state,
                score: 0.95,
            };
            assert_eq!(
                aim.guide(ring, true, 1000, &[]),
                Step::Adjust([expected, 0])
            );
        }
    }

    #[test]
    fn dry_land_recovery_uses_both_axes_and_keeps_small_corrections() {
        let mut aim = Aim::default();
        aim.lock([0.5, 0.5], false);
        let red = |cx, cy| ReticleCandidate {
            cx,
            cy,
            state: ReticleState::Red,
            score: 0.95,
        };
        assert_eq!(
            aim.guide(red(342, 170), true, 1000, &[]),
            Step::Adjust([360, 250])
        );
        assert_eq!(
            aim.guide(red(454, 248), true, 1000, &[]),
            Step::Adjust([460, 250])
        );
        let mut fine = Aim::default();
        fine.lock([0.5, 0.5], false);
        assert_eq!(
            fine.guide(red(636, 360), true, 1000, &[]),
            Step::Adjust([10, 0])
        );
    }
    #[test]
    fn direct_feedback_cannot_repeat_a_sweep_on_a_stale_capture() {
        let mut aim = Aim::new(true);
        aim.lock([0.75, 0.5], false);
        assert_eq!(aim.pressed(1000), 160);
        let fish = Fish {
            bounds: [940., 340., 40., 40.],
            score: 0.9,
            gold: false,
        };
        let ring = |cx, state| ReticleCandidate {
            cx,
            cy: 360,
            state,
            score: 0.94,
        };
        let miss = ring(560, ReticleState::Miss);
        let see = |aim: &mut Aim, t| {
            assert!(aim.follow(t, &[fish], false, Some(&[])));
        };
        see(&mut aim, 1.28);
        assert_eq!(aim.guide(miss, true, 1280, &[]), Step::Adjust([998, 0]));
        assert_eq!(aim.sent(1310), 95);
        see(&mut aim, 1.42);
        assert_eq!(aim.guide(miss, true, 1420, &[]), Step::Observe(15));
        see(&mut aim, 1.48);
        assert_eq!(
            aim.guide(ring(870, ReticleState::Miss), true, 1480, &[]),
            Step::Observe(30)
        );
        see(&mut aim, 1.55);
        assert!(matches!(
            aim.guide(ring(871, ReticleState::Miss), true, 1550, &[]),
            Step::Adjust([190..=198, 0])
        ));
        assert_eq!(aim.sent(1560), 50);
        see(&mut aim, 1.65);
        assert_eq!(
            aim.guide(ring(952, ReticleState::Hit), true, 1650, &[]),
            Step::Release
        );
        aim.finish(true);
        aim.lock([0.75, 0.5], false);
        assert!(aim.gains.control.calibrated);
        assert!((aim.gains.control.gains[0] - 998. / 311.).abs() < 1e-6);
        assert_eq!(aim.gains.control.gains[1], 3.2);
    }
}
