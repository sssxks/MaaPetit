//! Keep the cast tied to the confirmed fish as the camera changes on press.
mod track;

use petit_game::AimCamera;
use petit_hud::{Fish, ReticleCandidate, ReticleState};
use track::Track;

#[derive(Default)]
pub(super) struct Aim {
    target: Track,
    camera: AimCamera,
    axes: [Axis; 2],
    calibrated: bool,
}

struct Axis {
    gain: f64,
    previous: Option<(f64, i32)>,
}

impl Default for Axis {
    fn default() -> Self {
        Self {
            gain: 3.2,
            previous: None,
        }
    }
}
impl Axis {
    fn observe(&mut self, current: f64) -> bool {
        let Some((start, sent)) = self.previous.take() else {
            return false;
        };
        let observed = current - start;
        if sent.abs() < 40 || observed.abs() < 6. {
            return false;
        }
        let gain = f64::from(sent) / observed;
        if !(0.5 * self.gain..=2. * self.gain).contains(&gain) {
            return false;
        }
        self.gain = (0.6 * self.gain + 0.4 * gain).clamp(0.5, 12.);
        true
    }

    fn step(&mut self, current: f64, error: f64, limit: i32, minimum: f64) -> i32 {
        let mut delta = (error * self.gain).round_ties_even() as i32;
        if delta == 0 && error.abs() >= minimum {
            delta = error.signum() as i32;
        }
        delta = delta.clamp(-limit, limit);
        self.previous = Some((current, delta));
        delta
    }
}

impl Aim {
    pub fn lock(&mut self, [x, y]: [f32; 2], gold: bool) {
        self.camera.reset();
        self.target
            .lock([f64::from(x) * 1280., f64::from(y) * 720.], gold);
        for axis in &mut self.axes {
            axis.previous = None;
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
        self.calibrated |= self.axes[0].observe(u);
        self.calibrated |= self.axes[1].observe(v);
        // _ReticleServo.approach_move, non-direct correction. A red
        // reticle cannot lock until it has moved back over water.
        let red = ring.state == ReticleState::Red;
        let (mut scale, mut horizontal, vertical): (f64, i32, i32) = match red {
            true if distance > 150. => (0.92, 460, 250),
            true if distance > 75. => (0.88, 380, 240),
            true => (0.85, 260, 200),
            false if distance > 150. => (0.85, 320, 210),
            false if distance > 75. => (0.68, 260, 180),
            false => (0.55, 160, 125),
        };
        if !self.calibrated {
            scale = scale.min(0.78);
            horizontal = horizontal.min(360);
        }
        let minimum = if red { 3. } else { 5. };
        (
            false,
            [
                self.axes[0].step(u, dx * scale, horizontal, minimum),
                self.axes[1].step(v, dy * scale, vertical, minimum),
            ],
        )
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
        let mut axis = Axis::default();
        for (position, expected) in [(0., 160), (-40., 160), (-38., 160), (2., 176)] {
            axis.observe(position);
            assert_eq!(axis.step(position, 50., 200, 5.), expected);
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
            let mut aim = Aim {
                calibrated,
                ..Aim::default()
            };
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
