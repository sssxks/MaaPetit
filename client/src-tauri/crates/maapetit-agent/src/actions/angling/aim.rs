//! Keep the cast tied to the confirmed fish as the camera changes on press.
use super::vision;
use petit_hud::{Fish, ReticleCandidate, ReticleState};

#[derive(Default)]
pub(super) struct Aim {
    target: [f32; 2],
    axes: [Axis; 2],
}

struct Axis {
    gain: f32,
    previous: Option<(f32, i32)>,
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
    fn step(&mut self, current: f32, error: f32, scale: f32, limit: i32) -> i32 {
        if let Some((start, sent)) = self.previous.take() {
            let observed = current - start;
            if sent.abs() >= 40 && observed.abs() >= 6. {
                let gain = sent as f32 / observed;
                if (0.5 * self.gain..=2. * self.gain).contains(&gain) {
                    self.gain = (0.6 * self.gain + 0.4 * gain).clamp(0.5, 12.);
                }
            }
        }
        let delta = ((error * self.gain * scale).round() as i32).clamp(-limit, limit);
        self.previous = Some((current, delta));
        delta
    }
}

impl Aim {
    pub fn lock(&mut self, [x, y]: [f32; 2]) {
        self.target = [x * 1280., y * 720.];
        for axis in &mut self.axes {
            axis.previous = None;
        }
    }

    pub fn follow(&mut self, shadows: &[Fish], gold_only: bool) -> bool {
        let [x, y] = self.target;
        let nearest = shadows
            .iter()
            .filter(|fish| !gold_only || fish.gold)
            .map(vision::point)
            .map(|[u, v, _]| ((u - x).hypot(v - y), [u, v]))
            .filter(|(distance, _)| *distance <= 145.)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, point)) = nearest {
            self.target = point;
            true
        } else {
            false
        }
    }

    /// No movement is requested without a current ring. A red (invalid)
    /// ring must not be interpreted as a successful cast even at zero error.
    pub fn guide(&mut self, ring: ReticleCandidate, visible: bool) -> (bool, [i32; 2]) {
        let [x, y] = self.target;
        let (u, v) = (ring.cx as f32, ring.cy as f32);
        let (dx, dy) = (x - u, y - v);
        let distance = dx.hypot(dy);
        if ring.state == ReticleState::Hit && distance <= 90. {
            return (true, [0; 2]);
        }
        if !visible {
            return (false, [0; 2]);
        }
        if distance <= 5. {
            return (false, [0; 2]);
        }
        let (scale, horizontal, vertical) = if distance > 150. {
            (0.78, 320, 210)
        } else if distance > 75. {
            (0.68, 260, 180)
        } else {
            (0.55, 160, 125)
        };
        (
            false,
            [
                self.axes[0].step(u, dx, scale, horizontal),
                self.axes[1].step(v, dy, scale, vertical),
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
        aim.lock([0.5, 0.5]);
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
        assert_eq!(axis.step(0., 100., 0.5, 200), 160);
        assert_eq!(axis.step(-40., 100., 0.5, 200), 160);
        assert_eq!(axis.step(-38., 100., 0.5, 200), 160);
        assert_eq!(axis.step(2., 100., 0.5, 200), 176);
    }
}
