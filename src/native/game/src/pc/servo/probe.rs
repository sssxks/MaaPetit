//! Sample six absolute points about a stationary shadow. Incremental
//! offsets would accumulate clamping and camera errors across the sweep.
use super::ReticleControl;
use petit_hud::ReticleState;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReticleProbe {
    pub anchor: [f64; 2],
    pub scale: f64,
    step: u8,
}

pub struct ProbeFrame {
    pub fish: [f64; 2],
    pub large: bool,
    pub state: ReticleState,
    /// Distance to the intended intercept, including any measured bias.
    pub distance: f64,
    pub following: bool,
    pub flick: bool,
    /// A segmented bank provides a separate, water-side center.
    pub bank_distance: Option<f64>,
    pub stale: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProbePlan {
    Track,
    Keep,
    Move(ReticleProbe),
    Lost,
    Exhausted,
}

impl ReticleProbe {
    pub const OFFSETS: [[i32; 2]; 6] = [
        [42, 0],
        [28, -32],
        [-28, -32],
        [-42, 0],
        [-28, 32],
        [28, 32],
    ];

    pub fn at(anchor: [f64; 2], scale: f64, step: u8) -> Option<Self> {
        (usize::from(step) <= Self::OFFSETS.len()).then_some(Self {
            anchor,
            scale,
            step,
        })
    }

    /// Zero is the optional centering move before the sweep.
    pub fn step(self) -> u8 {
        self.step
    }

    pub fn shift(&mut self, [x, y]: [f64; 2]) {
        if x.hypot(y) >= 2. {
            self.anchor[0] += x;
            self.anchor[1] += y;
        }
    }

    pub fn plan(previous: Option<Self>, frame: ProbeFrame) -> ProbePlan {
        if frame.following {
            return ProbePlan::Track;
        }
        let [x, y] = frame.fish;
        let active = previous.filter(|p| (x - p.anchor[0]).hypot(y - p.anchor[1]) <= 48.);
        if !matches!(frame.state, ReticleState::Miss | ReticleState::Red) {
            return if active.is_some() {
                ProbePlan::Keep
            } else {
                ProbePlan::Track
            };
        }
        if let Some(mut probe) = active {
            if frame.stale && probe.step > 0 {
                return ProbePlan::Lost;
            }
            if usize::from(probe.step) == Self::OFFSETS.len() {
                return ProbePlan::Exhausted;
            }
            probe.step += 1;
            return ProbePlan::Move(probe);
        }
        if frame.distance > 34. {
            return ProbePlan::Track;
        }
        let red = frame.state == ReticleState::Red;
        let center = match frame.bank_distance {
            Some(distance) => distance > 6.,
            None => frame.flick && !red && frame.distance > 6.,
        };
        ProbePlan::Move(Self {
            anchor: frame.fish,
            scale: if frame.large || red { 1.35 } else { 1. },
            step: u8::from(!center),
        })
    }

    pub fn point(self) -> [f64; 2] {
        let [x, y] = self.anchor;
        let Some(index) = self.step.checked_sub(1) else {
            return self.anchor;
        };
        let [dx, dy] = Self::OFFSETS[usize::from(index)];
        [
            x + f64::from(dx) * self.scale,
            y + f64::from(dy) * self.scale,
        ]
    }

    /// Sweep parallel to the bank, alternating sides of the safe center.
    pub fn along_bank(self, [x, y]: [f64; 2], [nx, ny]: [f64; 2]) -> Option<[f64; 2]> {
        let length = nx.hypot(ny);
        if length == 0. {
            return None;
        }
        let index = usize::from(self.step.checked_sub(1)?);
        let side = [14., -14., 24., -24., 9., -9.][index];
        Some([x + nx - side * ny / length, y + ny + side * nx / length])
    }

    /// Independent waypoints and bank-aligned moves use fixed mouse limits.
    pub fn fixed_move(point: [f64; 2], ring: [f64; 2], gains: [f64; 2]) -> [i32; 2] {
        Self::movement(point, ring, gains, [320, 220])
    }

    fn movement(point: [f64; 2], ring: [f64; 2], gains: [f64; 2], limits: [i32; 2]) -> [i32; 2] {
        std::array::from_fn(|i| {
            let delta = ((point[i] - ring[i]) * gains[i]).round_ties_even() as i32;
            delta.clamp(-limits[i], limits[i])
        })
    }
}

impl ReticleControl {
    pub fn probe(&self, probe: ReticleProbe, ring: [f64; 2]) -> [i32; 2] {
        ReticleProbe::movement(probe.point(), ring, self.gains, self.limits([320, 220]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> ProbeFrame {
        ProbeFrame {
            fish: [600., 290.],
            large: false,
            state: ReticleState::Miss,
            distance: 34.,
            following: false,
            flick: true,
            bank_distance: None,
            stale: false,
        }
    }

    fn moved(plan: ProbePlan) -> ReticleProbe {
        let ProbePlan::Move(probe) = plan else {
            panic!("expected movement, got {plan:?}")
        };
        probe
    }

    #[test]
    fn center_then_follow_the_translated_anchor_for_six_steps() {
        let mut probe = moved(ReticleProbe::plan(None, frame()));
        assert_eq!(probe.step(), 0);
        probe.shift([1., 1.]);
        assert_eq!(probe.anchor, [600., 290.]);
        probe.shift([12., -2.]);
        for expected in [
            [654., 288.],
            [640., 256.],
            [584., 256.],
            [570., 288.],
            [584., 320.],
            [640., 320.],
        ] {
            probe = moved(ReticleProbe::plan(
                Some(probe),
                ProbeFrame {
                    distance: 88.,
                    ..frame()
                },
            ));
            assert_eq!(probe.point(), expected);
        }
        assert_eq!(
            ReticleProbe::plan(Some(probe), frame()),
            ProbePlan::Exhausted
        );
        assert_eq!(
            ReticleProbe::plan(
                Some(probe),
                ProbeFrame {
                    following: true,
                    ..frame()
                }
            ),
            ProbePlan::Track
        );
    }

    #[test]
    fn start_again_after_motion_and_stop_on_old_unverified_coordinates() {
        let red = || ProbeFrame {
            state: ReticleState::Red,
            ..frame()
        };
        let first = moved(ReticleProbe::plan(None, red()));
        assert_eq!(first.step(), 1);
        assert_eq!(first.scale, 1.35);
        assert_eq!(
            first.along_bank([600., 290.], [3., 4.]),
            Some([591.8, 302.4])
        );
        assert_eq!(first.along_bank([600., 290.], [0.; 2]), None);
        let stale = ProbeFrame {
            stale: true,
            ..red()
        };
        assert_eq!(ReticleProbe::plan(Some(first), stale), ProbePlan::Lost);
        let gap = ProbeFrame {
            fish: [649., 290.],
            bank_distance: Some(7.),
            ..red()
        };
        let center = moved(ReticleProbe::plan(Some(first), gap));
        assert_eq!(center.step(), 0);
        assert_eq!(center.anchor, [649., 290.]);
        assert_eq!(
            ReticleProbe::plan(
                Some(first),
                ProbeFrame {
                    state: ReticleState::Hit,
                    ..frame()
                }
            ),
            ProbePlan::Keep
        );
    }

    #[test]
    fn per_axis_chunk_limits_differ_from_fixed_waypoints() {
        let probe = ReticleProbe::at([500., 500.], 1., 2).unwrap();
        let gains = [3.2, 40.];
        let mut control = ReticleControl {
            gains,
            confidence: [1; 2],
            calibrated: true,
            flick: true,
            chunks: 16,
        };
        let ring = [345., 500.];
        assert_eq!(control.probe(probe, ring), [320, -1280]);
        control.chunks = 1;
        assert_eq!(control.probe(probe, ring), [320, -260]);
        assert_eq!(
            ReticleProbe::fixed_move(probe.point(), ring, gains),
            [320, -220]
        );
    }
}
