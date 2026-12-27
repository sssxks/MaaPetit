//! Keep the cast tied to the confirmed fish as the camera changes on press.
mod calibration;
mod feedback;
mod sensitivity;
mod track;

use super::{vision::AimView, Area};
use crate::actions::viewport::View;
use feedback::{Feedback, Input, Response, Sample};
use petit_game::{
    AimCamera, CenterNudge, CenterTarget, Centering, Correction, FlickObservation, ProbeFrame,
    ProbePlan, ReticleControl, ReticleProbe,
};
use petit_hud::{Fish, ReticleCandidate, ReticleState};
use sensitivity::{Adaptation, Move, Sensitivity};
use track::Track;

#[derive(Default)]
pub(super) struct Aim {
    target: Track,
    camera: AimCamera,
    gains: Sensitivity,
    previous: Option<Input>,
    probe: Option<ReticleProbe>,
    adaptation: Adaptation,
    response: Response,
    stuck: u8,
    flick: bool,
    first: bool,
    seen_ring: bool,
    nudges: u32,
    deadline: u64,
    frame: i64,
    captured_at: f64,
}

#[derive(PartialEq, Debug)]
pub(super) enum Step {
    Observe(u64),
    Adjust([i32; 2]),
    Withdraw,
    Reject,
    Release,
}

impl Aim {
    pub fn new(flick: bool) -> Self {
        Self {
            flick,
            ..Self::default()
        }
    }

    pub fn for_display(flick: bool, area: Area, view: View) -> Self {
        let mut aim = Self::new(flick);
        let [_, _, w, h] = view.0;
        aim.gains = Sensitivity::for_scale(view.vertical());
        if flick {
            if let Some(cache) = calibration::Calibration::open(&crate::data_dir(), area, [w, h]) {
                aim.adaptation = Adaptation::load(cache);
            }
        }
        aim
    }

    pub fn lock(&mut self, [x, y]: [f32; 2], gold: bool) {
        self.camera.reset();
        self.target
            .lock([f64::from(x) * 1280., f64::from(y) * 720.], gold);
        self.previous = None;
        self.seen_ring = false;
        self.probe = None;
        self.nudges = 0;
        self.stuck = 0;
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

    pub fn gold(&self) -> bool {
        self.target.gold
    }

    pub fn finish(&mut self, success: bool) {
        // A reversal invalidates the whole trial, including earlier moves
        // whose displacement could already contain the start of that turn.
        if !self.target.swim.turned {
            self.gains.finish(&mut self.adaptation, success);
        }
    }

    pub fn capture(&mut self, now: f64, area: Area, held: Option<&[u8]>) -> AimView {
        let Some(pixels) = held else {
            return AimView::Ready;
        };
        self.frame += 1;
        self.captured_at = now;
        let [dx, dy] = self.camera.observe(pixels);
        match area {
            Area::Coast => AimView::Coast {
                refresh: self.frame == 1 || dx.hypot(dy) > 4.,
                tracking: self.target.confirmed(),
            },
            Area::Lake | Area::Bridge => AimView::Inland,
        }
    }

    pub fn follow(&mut self, shadows: &[Fish], gold_only: bool) -> bool {
        if self.frame == 0 {
            return self.target.ready(shadows);
        }
        let shift = self.camera.consume_fish_shift();
        if let Some(probe) = &mut self.probe {
            probe.shift(shift);
        }
        self.target
            .follow(self.captured_at, shadows, gold_only, shift)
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
        let mut at_limit = false;
        if let Some(input) = &self.previous {
            let mut timed_out = false;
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
                        timed_out: late,
                    } => {
                        timed_out = late;
                        at_limit = clamped;
                        if input.motion.direct {
                            self.adaptation.record(overshot);
                        }
                        learn && !clamped
                    }
                }
            } else {
                at_limit =
                    input.clamped(self.gains.control.gains, [u, v], self.camera.move_shift());
                !at_limit
            };
            // The initial sweep has its own settling window. A late sweep
            // or a changed reticle cannot confirm a blocked correction.
            let blocked = !hit
                && at_limit
                && (!timed_out || (!input.motion.direct && ring.state == ReticleState::Miss));
            self.stuck = if blocked { self.stuck + 1 } else { 0 };
            if self.stuck >= if timed_out { 2 } else { 3 } {
                return Step::Withdraw;
            }
            if learn {
                self.gains.settle(input, &reading, self.camera.move_shift());
            }
            self.previous = None;
        }

        let remaining = self.deadline.saturating_sub(now);
        self.gains.control.chunks = (1 + remaining.saturating_sub(120) / 12)
            .min(u64::from(ReticleControl::MAX_CHUNKS)) as u8;
        if hit && distance <= 85. {
            let edge = [x - u, y - v];
            let policy = if self.flick {
                Centering::SWEEP
            } else {
                Centering::SEGMENTED
            };
            let target = if !self.target.confirmed() || !self.target.unique {
                CenterTarget::Untracked
            } else if self.target.swim.moving() {
                CenterTarget::Moving(self.target.swim.lead().into())
            } else {
                CenterTarget::Stationary
            };
            let plan = policy.plan(edge, target, self.nudges, None);
            // A covered shadow can still be a good lock. Never use its
            // extrapolated center to issue another calibration move.
            if visible && !at_limit && remaining > 180 {
                if let CenterNudge::Move {
                    offset: [dx, dy], ..
                } = plan
                {
                    self.first = false;
                    self.nudges += 1;
                    return self.steer(reading, [u + dx, v + dy], distance, Correction::Center);
                }
            }
            if policy.can_release(edge, plan) {
                return Step::Release;
            }
        }
        if !visible {
            return Step::Adjust([0, 0]);
        }
        if self.target.confirmed() {
            let frame = ProbeFrame {
                fish: [x, y],
                large: self.target.large,
                state: ring.state,
                distance,
                following: self.target.swim.moving() && (!reading.red || distance >= 3.),
                flick: self.flick,
                bank_distance: None,
                stale: false,
            };
            match ReticleProbe::plan(self.probe, frame) {
                ProbePlan::Track => {
                    if self.probe.take().is_some() {
                        self.stuck = 0;
                    }
                }
                ProbePlan::Keep => {}
                ProbePlan::Exhausted | ProbePlan::Lost => return Step::Reject,
                ProbePlan::Move(probe) => {
                    if self.probe.is_none() {
                        self.stuck = 0;
                    }
                    self.probe = Some(probe);
                    self.first = false;
                    if probe.step() == 0 {
                        return self.steer(reading, [x, y], distance, Correction::Center);
                    }
                    let motion = Move {
                        sent: self.gains.control.probe(probe, [u, v]),
                        aim: probe.point(),
                        direct: false,
                        probing: true,
                    };
                    return self.record(reading, motion);
                }
            }
        }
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
        self.steer(reading, aim, distance, correction)
    }

    fn steer(
        &mut self,
        reading: FlickObservation,
        aim: [f64; 2],
        distance: f64,
        correction: Correction,
    ) -> Step {
        let direct = matches!(correction, Correction::Direct { .. });
        let sent = self.gains.approach(&reading, aim, distance, correction);
        self.record(
            reading,
            Move {
                sent,
                aim,
                direct,
                probing: false,
            },
        )
    }

    fn record(&mut self, reading: FlickObservation, step: Move) -> Step {
        let sent = step.sent;
        if sent != [0; 2] {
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

    fn sight(aim: &mut Aim, at: u64, dx: i32, dy: i32, state: ReticleState) -> Step {
        let fish = Fish {
            bounds: [630., 350., 20., 20.],
            score: 0.9,
            gold: false,
        };
        aim.capture(at as f64 / 1000., Area::Coast, Some(&[]));
        assert!(aim.follow(&[fish], false));
        let ring = ReticleCandidate {
            cx: 640 + dx,
            cy: 360 + dy,
            state,
            score: 0.95,
        };
        aim.guide(ring, true, at, &[])
    }

    #[test]
    fn coast_resets_water_and_reticle_exclusion_between_casts() {
        let mut aim = Aim::new(true);
        let fish = Fish {
            bounds: [500., 300., 24., 10.],
            score: 0.99,
            gold: false,
        };
        for start in [1., 10.] {
            aim.lock([0.4, 0.42], false);
            assert!(matches!(
                aim.capture(start, Area::Coast, Some(&[])),
                AimView::Coast {
                    refresh: true,
                    tracking: false
                }
            ));
            assert!(aim.follow(&[fish], false));
            assert!(matches!(
                aim.capture(start + 0.15, Area::Coast, Some(&[])),
                AimView::Coast {
                    refresh: false,
                    tracking: true
                }
            ));
        }
    }

    #[test]
    fn abandon_at_range_only_after_repeated_unresponsive_corrections() {
        for flick in [false, true] {
            let mut aim = Aim::new(flick);
            aim.lock([0.5; 2], false);
            aim.pressed(100);
            let mut now = 310;
            // Beyond a probe, but close enough not to trigger a direct sweep.
            assert!(matches!(
                sight(&mut aim, now, 70, 0, ReticleState::Miss),
                Step::Adjust(_)
            ));
            for attempt in 1..=if flick { 2 } else { 3 } {
                aim.sent(now);
                if flick {
                    for dt in [90, 200, 440] {
                        assert_eq!(
                            sight(&mut aim, now + dt, 70, 0, ReticleState::Miss),
                            Step::Observe(15)
                        );
                    }
                }
                now += 460;
                let result = sight(&mut aim, now, 70, 0, ReticleState::Miss);
                if attempt == if flick { 2 } else { 3 } {
                    assert_eq!(result, Step::Withdraw);
                } else {
                    assert!(matches!(result, Step::Adjust(_)));
                }
            }
        }
    }

    #[test]
    fn progress_resets_the_limit_and_a_solid_hit_wins() {
        let mut aim = Aim::new(false);
        aim.lock([0.5; 2], false);
        aim.pressed(100);
        for (i, dx) in [150, 150, 150, 70, 70, 70].into_iter().enumerate() {
            let now = 300 + i as u64 * 90;
            assert!(matches!(
                sight(&mut aim, now, dx, 0, ReticleState::Miss),
                Step::Adjust(_)
            ));
            aim.sent(now);
        }
        assert_eq!(sight(&mut aim, 900, 0, 0, ReticleState::Hit), Step::Release);
    }

    #[test]
    fn follow_six_absolute_points_then_withdraw_instead_of_repeating_the_center() {
        let mut aim = Aim::new(true);
        aim.lock([0.5; 2], false);
        aim.pressed(100);
        let mut at = 310;
        let mut current = [0, 0];
        let prior = aim.gains.control.gains;
        for [x, y] in ReticleProbe::OFFSETS {
            let step = sight(&mut aim, at, current[0], current[1], ReticleState::Miss);
            let Step::Adjust([dx, dy]) = step else {
                panic!("unexpected {step:?}")
            };
            assert!(aim.previous.as_ref().unwrap().motion.probing);
            // Each delivered sample is taken at the previous waypoint.
            assert!((f64::from(dx) / prior[0] - f64::from(x - current[0])).abs() < 1.);
            assert!((f64::from(dy) / prior[1] - f64::from(y - current[1])).abs() < 1.);
            current = [x, y];
            aim.sent(at);
            at += 110;
        }
        assert_eq!(
            sight(&mut aim, at, current[0], current[1], ReticleState::Miss),
            Step::Reject
        );
        aim.finish(false);
        aim.lock([0.5; 2], false);
        assert_eq!(aim.gains.control.gains, prior);
        aim.pressed(at + 1);
        assert_eq!(
            sight(&mut aim, at + 215, 0, 0, ReticleState::Hit),
            Step::Release
        );
    }

    #[test]
    fn center_before_the_sweep_and_respect_a_new_solid_lock() {
        let mut aim = Aim::new(true);
        aim.lock([0.5; 2], false);
        aim.pressed(100);
        assert!(matches!(
            sight(&mut aim, 310, -30, 0, ReticleState::Miss),
            Step::Adjust([1..=128, 0])
        ));
        assert!(!aim.previous.as_ref().unwrap().motion.probing);
        aim.sent(315);
        assert_eq!(sight(&mut aim, 420, 0, 0, ReticleState::Hit), Step::Release);
    }

    #[test]
    fn verify_stationary_locks_once_and_use_the_flick_threshold() {
        let fish = Fish {
            bounds: [620., 340., 40., 40.],
            score: 0.92,
            gold: false,
        };
        let ring = |cx| ReticleCandidate {
            cx,
            cy: 360,
            state: ReticleState::Hit,
            score: 0.96,
        };
        for (flick, small) in [(false, 16), (true, 22)] {
            let mut aim = Aim::new(flick);
            aim.lock([0.5, 0.5], false);
            aim.pressed(1000);
            aim.capture(1.20, Area::Coast, Some(&[]));
            assert!(aim.follow(&[fish], false));
            assert_eq!(aim.guide(ring(640 - small), true, 1200, &[]), Step::Release);
            // The ordinary and flick paths have different first-nudge thresholds.
            assert!(matches!(
                aim.guide(ring(639 - small), true, 1210, &[]),
                Step::Adjust([1..=160, 0])
            ));
            aim.sent(1220);
            aim.capture(1.48, Area::Coast, Some(&[]));
            assert!(aim.follow(&[fish], false));
            assert_eq!(aim.guide(ring(618), true, 1480, &[]), Step::Release);
            assert_eq!(aim.nudges, 1);
            aim.lock([0.5, 0.5], false);
            assert_eq!(aim.nudges, 0);
        }
    }

    #[test]
    fn never_recenter_an_occluded_fish_or_release_a_distant_lock_at_timeout() {
        let mut aim = Aim::new(true);
        aim.lock([0.5, 0.5], false);
        aim.pressed(1000);
        let ring = |cx| ReticleCandidate {
            cx,
            cy: 360,
            state: ReticleState::Hit,
            score: 0.96,
        };
        assert_eq!(aim.guide(ring(603), false, 1300, &[]), Step::Release);
        assert_eq!(aim.guide(ring(606), true, 7860, &[]), Step::Release);
        assert!(matches!(
            aim.guide(ring(600), true, 7860, &[]),
            Step::Adjust(_)
        ));
        assert_eq!(aim.nudges, 0);
    }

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
    fn tall_displays_account_for_vertical_scale_in_both_command_and_feedback() {
        use ReticleState::Miss;
        for flick in [false, true] {
            let mut aim = Aim::for_display(flick, Area::Bridge, View([0, 0, 1920, 1200]));
            aim.lock([0.5, 0.5], false);
            assert!((aim.gains.control.gains[1] - 3.2 / 0.9).abs() < 1e-12);
            aim.pressed(1000);
            assert!(matches!(sight(&mut aim,1300,0,130,Miss), Step::Adjust([_,dy]) if dy!=0));
            let motion = &aim.previous.unwrap().motion;
            assert!((motion.vertical_scale - 0.9).abs() < 1e-12);
            assert!((motion.expected[1] - motion.sent[1] as f64 * 0.9 / 3.2).abs() < 1e-10);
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
            aim.capture(t, Area::Coast, Some(&[]));
            assert!(aim.follow(&[fish], false));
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
