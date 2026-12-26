//! Keep the cast tied to the confirmed fish as the camera changes on press.
mod track;

use petit_game::{AimCamera, Correction, GainObservation, ReticleCalibration, ReticleControl};
use petit_hud::{Fish, ReticleCandidate, ReticleState};
use track::Track;

#[derive(Default)]
pub(super) struct Aim {
    target: Track,
    camera: AimCamera,
    gains: Sensitivity,
    previous: Option<Movement>,
}

struct Movement {
    origin: [f64; 2],
    sent: [i32; 2],
}

impl Movement {
    fn travel(&self, ring: [f64; 2], shift: [f64; 2]) -> [i32; 2] {
        std::array::from_fn(|i| (ring[i] - self.origin[i] - shift[i]).round_ties_even() as i32)
    }
}

struct Sensitivity {
    control: ReticleControl,
    samples: ReticleCalibration,
}

impl Default for Sensitivity {
    fn default() -> Self {
        Self {
            control: ReticleControl {
                gains: [3.2; 2],
                confidence: [0; 2],
                calibrated: false,
                flick: false,
                chunks: ReticleControl::MAX_CHUNKS,
            },
            samples: ReticleCalibration::default(),
        }
    }
}

impl Sensitivity {
    fn observe(&mut self, sample: GainObservation) {
        let control = &mut self.control;
        let learned = self.samples.learn(control.gains, sample);
        for (axis, proposal) in learned.into_iter().enumerate() {
            if let Some(gain) = proposal {
                control.gains[axis] = gain;
                control.confidence[axis] = (control.confidence[axis] + 1).min(2);
                control.calibrated = true;
            }
        }
    }
}

impl Aim {
    pub fn lock(&mut self, [x, y]: [f32; 2], gold: bool) {
        self.camera.reset();
        self.target
            .lock([f64::from(x) * 1280., f64::from(y) * 720.], gold);
        self.previous = None;
        self.gains.samples = ReticleCalibration::default();
        for gain in &mut self.gains.control.gains {
            *gain = (*gain * 10000.).round_ties_even().clamp(5000., 100000.) / 10000.;
        }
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
        self.camera.observe(pixels);
        self.target
            .follow(now, shadows, gold_only, self.camera.consume_fish_shift())
    }

    /// No movement is requested without a current ring. A red (invalid)
    /// ring must not be interpreted as a successful cast even at zero error.
    pub fn guide(&mut self, ring: ReticleCandidate, visible: bool) -> (bool, [i32; 2]) {
        let [x, y] = self.target.point;
        let (u, v) = (f64::from(ring.cx), f64::from(ring.cy));
        let (dx, dy) = (x - u, y - v);
        let distance = dx.hypot(dy);
        if ring.state == ReticleState::Hit && distance <= 90. {
            return (true, [0; 2]);
        }
        if !visible {
            return (false, [0; 2]);
        }
        let red = ring.state == ReticleState::Red;
        if let Some(previous) = self.previous.take() {
            self.gains.observe(GainObservation {
                sent: previous.sent,
                travel: previous.travel([u, v], self.camera.move_shift()),
                flick: false,
                direct: false,
                red,
            });
        }
        let (lx, ly) = if ring.state == ReticleState::Miss {
            self.target.swim.lead()
        } else {
            (0., 0.)
        };
        let sent = self.gains.control.approach(
            [dx + lx, dy + ly],
            distance,
            red,
            Correction::Track,
            |_| 0.,
        );
        if sent != [0; 2] {
            self.previous = Some(Movement {
                origin: [u, v],
                sent,
            });
            self.camera.mark_move_origin();
        }
        (false, sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(aim.guide(ring(400, 600, Hit), true), (false, [320, -210]));
        assert_eq!(aim.guide(ring(520, 460, Miss), false), (false, [0, 0]));
        assert_eq!(aim.guide(ring(640, 360, Red), true), (false, [0, 0]));
        assert_eq!(aim.guide(ring(640, 360, Miss), true), (false, [0, 0]));
        assert_eq!(aim.guide(ring(637, 361, Hit), false), (true, [0, 0]));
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
    fn camera_follow_is_subtracted_before_calibration() {
        let m = Movement {
            origin: [500., 340.],
            sent: [800, 0],
        };
        assert_eq!(m.travel([600., 260.], [-100., -80.]), [200, 0]);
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
            assert_eq!(aim.guide(ring, true), (false, [expected, 0]));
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
        assert_eq!(aim.guide(red(342, 170), true), (false, [360, 250]));
        assert_eq!(aim.guide(red(454, 248), true), (false, [460, 250]));
        let mut fine = Aim::default();
        fine.lock([0.5, 0.5], false);
        assert_eq!(fine.guide(red(636, 360), true), (false, [10, 0]));
    }
}
