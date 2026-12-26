//! Mouse counts per reference pixel. Keep the two axes independent:
//! vertical travel can be clipped even when horizontal travel is clean.
mod center;
mod probe;

pub use center::{CenterNudge, CenterTarget, Centering};
pub use probe::{ProbeFrame, ProbePlan, ReticleProbe};
use std::num::NonZeroU32;

/// Round cumulative positions to even so the chunks sum to the exact move.
pub fn reticle_chunks(delta: [i32; 2], limits: [NonZeroU32; 2]) -> impl Iterator<Item = [i32; 2]> {
    let count = |axis: usize| delta[axis].unsigned_abs().div_ceil(limits[axis].get());
    let steps = count(0).max(count(1));
    let mut previous = [0, 0];
    (1..=steps).map(move |step| {
        let position = delta
            .map(|n| (f64::from(n) * f64::from(step) / f64::from(steps)).round_ties_even() as i32);
        let last = std::mem::replace(&mut previous, position);
        [position[0] - last[0], position[1] - last[1]]
    })
}

pub struct GainObservation {
    pub sent: [i32; 2],
    /// Ring displacement after subtracting the measured camera translation.
    pub travel: [i32; 2],
    pub flick: bool,
    pub direct: bool,
    pub red: bool,
}

#[derive(Default)]
pub struct ReticleCalibration {
    candidates: [Option<(i32, f64)>; 2],
}

impl ReticleCalibration {
    /// A direct move across a bank or zoom can give a suspect gain.
    /// Accept that estimate only if an independent correction agrees.
    pub fn learn(&mut self, gains: [f64; 2], sample: GainObservation) -> [Option<f64>; 2] {
        std::array::from_fn(|axis| {
            let gain = gains[axis];
            let sent = sample.sent[axis];
            let delta = sample.travel[axis];
            if sent.unsigned_abs() < 40
                || (sample.flick && (sent.unsigned_abs() < 60 || sample.red))
            {
                return None;
            }
            let candidate = self.candidates[axis].take();
            if delta.unsigned_abs() < if sample.flick { 12 } else { 6 } {
                return None;
            }
            let observed = f64::from(sent) / f64::from(delta);
            if !(0.35..=12.).contains(&observed) {
                return None;
            }
            let expected = f64::from(sent) / gain;
            if (sample.direct || sample.flick)
                && (f64::from(delta) - expected).abs() > 8_f64.max(expected.abs() * 0.25)
            {
                if !sample.flick || delta.unsigned_abs() < 20 {
                    return None;
                }
                if sample.direct {
                    if (0.5 * gain..=2. * gain).contains(&observed) {
                        self.candidates[axis] = Some((sent, observed));
                    }
                    return None;
                }
                let (first_sent, first_gain) = candidate?;
                let same_direction = first_sent.signum() == sent.signum();
                if same_direction == (first_gain > gain)
                    && (first_gain - observed).abs() <= first_gain * 0.10
                {
                    let weight = if first_gain > gain { 0.8 } else { 0.95 };
                    return Some(gain + weight * (first_gain.min(observed) - gain));
                }
                return None;
            }
            if sample.flick && sample.direct && sent.unsigned_abs() < 120 {
                return None;
            }
            let weight = if sample.flick && sample.direct {
                0.20
            } else {
                0.45
            };
            Some((1. - weight) * gain + weight * observed)
        })
    }
}

/// The first sweep is one feedback interval, possibly several mouse inputs.
/// A centering correction should brake less than ordinary tracking near a hit.
#[derive(Clone, Copy)]
pub enum Correction {
    Direct { overran: bool },
    Track,
    Center,
}

pub struct ReticleControl {
    pub gains: [f64; 2],
    pub confidence: [u8; 2],
    pub calibrated: bool,
    pub flick: bool,
    pub chunks: u8,
}

impl ReticleControl {
    pub const CHUNK: [NonZeroU32; 2] =
        [NonZeroU32::new(460).unwrap(), NonZeroU32::new(260).unwrap()];
    pub const MAX_CHUNKS: u8 = 16;

    pub fn limits(&self, base: [i32; 2]) -> [i32; 2] {
        std::array::from_fn(|axis| {
            let mut limit = base[axis];
            if self.flick && self.confidence[axis] > 0 {
                limit =
                    (f64::from(limit) * (self.gains[axis] / 3.2).max(1.)).round_ties_even() as i32;
            }
            let chunks = self.chunks.clamp(1, Self::MAX_CHUNKS);
            limit.min(Self::CHUNK[axis].get() as i32 * i32::from(chunks))
        })
    }

    /// A small cross-axis error need not throttle a calibrated sweep.
    pub fn direct_confidence([x, y]: [f64; 2], [sx, sy]: [u8; 2]) -> u8 {
        let significant = (0.2 * x.abs().max(y.abs())).max(6.);
        let axis = |d: f64, samples: u8| {
            if d.abs() >= significant {
                samples.min(2)
            } else {
                2
            }
        };
        axis(x, sx).min(axis(y, sy))
    }

    /// Distance is measured to the current shadow. The error can also
    /// include lead, so its length is not necessarily that distance.
    pub fn approach(
        &self,
        error: [f64; 2],
        distance: f64,
        red: bool,
        correction: Correction,
        passive_x: impl FnOnce(i32) -> f64,
    ) -> [i32; 2] {
        let [x, y] = error;
        let [gx, gy] = self.gains;
        if let Correction::Direct { overran } = correction
            && distance > 75.
        {
            let rank = usize::from(Self::direct_confidence(error, self.confidence));
            let mut fraction: f64 = [0.78, 0.84, 1.][rank];
            if red {
                fraction = fraction.min(0.82);
            }
            if overran {
                fraction = fraction.min(0.90);
            }
            let budget = [4, 7, 10][rank];
            let [mx, my] = self.limits(Self::CHUNK.map(|v| budget * v.get() as i32));
            let [dx, dy] = [x * gx, y * gy];
            let scale = (dx.abs() / f64::from(mx)).max(dy.abs() / f64::from(my));
            if scale > 1. {
                fraction = fraction.min(1. / scale);
            }
            let send_y = (dy * fraction).round_ties_even() as i32;
            let send_x = ((x * fraction - passive_x(send_y)) * gx).round_ties_even() as i32;
            return [send_x.clamp(-mx, mx), send_y];
        }

        // A red ring cannot lock until it has left the bank.
        let (mut scale, mut horizontal, vertical): (f64, i32, i32) = match red {
            true if distance > 150. => (0.92, 460, 250),
            true if distance > 75. => (0.88, 380, 240),
            true => (0.85, 260, 200),
            false if distance > 150. => (0.85, 320, 210),
            false if distance > 75. => (0.68, 260, 180),
            false if matches!(correction, Correction::Center) => (0.85, 160, 125),
            false => (0.55, 160, 125),
        };
        if !self.calibrated {
            scale = scale.min(0.78);
            horizontal = horizontal.min(360);
        }
        let [mx, my] = self.limits([horizontal, vertical]);
        let minimum = if red { 3. } else { 5. };
        let bounded = |error: f64, gain: f64, cap: i32| {
            let delta = (error * gain).round_ties_even() as i32;
            if delta == 0 && error.abs() >= minimum {
                error.signum() as i32
            } else {
                delta.clamp(-cap, cap)
            }
        };
        let dy = bounded(y * scale, gy, my);
        [bounded(x * scale - passive_x(dy), gx, mx), dy]
    }
}

/// Ring travel along the commanded direction in reference pixels. The
/// caller subtracts background motion before projecting the observed step.
#[derive(Clone, Copy, Debug)]
pub struct ReticleResponse {
    pub expected: f64,
    pub actual: f64,
    pub progress: f64,
}

impl ReticleResponse {
    pub fn measure(gain: [f64; 2], sent: [i32; 2], travel: [i32; 2]) -> Option<Self> {
        let x = f64::from(sent[0]) / gain[0].max(0.1);
        let y = f64::from(sent[1]) / gain[1].max(0.1);
        let expected = x.hypot(y);
        if expected < 10. {
            return None;
        }
        let [rx, ry] = travel.map(f64::from);
        Some(Self {
            expected,
            actual: rx.hypot(ry),
            progress: (rx * x + ry * y) / expected,
        })
    }

    pub fn awaiting(self, near: bool) -> bool {
        self.progress
            < if near {
                4_f64.min(self.expected * 0.25)
            } else {
                8_f64.min(self.expected * 0.35)
            }
    }

    pub fn clamped(self, near: bool, screen_distance: f64) -> bool {
        if near && !self.awaiting(true) {
            return false;
        }
        self.actual < 6_f64.min(self.expected * 0.25)
            || (screen_distance < 6. && self.progress < 6_f64.min(self.expected * 0.15))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perpendicular_motion_cannot_acknowledge_a_mouse_move() {
        let step = |d| ReticleResponse::measure([4.; 2], [160, 0], d).unwrap();
        assert!(step([0, -50]).awaiting(false));
        assert!(step([0, -50]).clamped(false, 0.));
        assert!(!step([0, -50]).clamped(false, 50.));
        assert!(!step([4, 0]).awaiting(true));
        assert!(step([4, 0]).awaiting(false));
        assert!(!step([4, 0]).clamped(true, 4.));
    }

    #[test]
    fn direct_sweep_respects_observed_axes_bank_margin_and_time() {
        let mut control = ReticleControl {
            gains: [3.2; 2],
            confidence: [0, 0],
            calibrated: false,
            flick: true,
            chunks: ReticleControl::MAX_CHUNKS,
        };
        let direct = Correction::Direct { overran: false };
        let sweep =
            |c: &ReticleControl, error: [f64; 2], red| c.approach(error, 400., red, direct, |_| 0.);
        assert_eq!(sweep(&control, [400., 0.], false), [998, 0]);
        control.confidence = [2, 0];
        assert_eq!(sweep(&control, [400., -79.], false), [1280, -253]);
        assert_eq!(sweep(&control, [400., -80.], false), [998, -200]);
        assert_eq!(sweep(&control, [400., 0.], true), [1050, 0]);
        control.chunks = 1;
        assert_eq!(sweep(&control, [400., -400.], false), [260, -260]);
    }

    #[test]
    fn perspective_uses_sent_vertical_counts_after_rounding_and_clamping() {
        let control = ReticleControl {
            gains: [4., 4.],
            confidence: [2; 2],
            calibrated: true,
            flick: false,
            chunks: 1,
        };
        let shift = |sent| f64::from(sent) / 10.;
        assert_eq!(
            control.approach([10., 100.], 100., false, Correction::Track, shift),
            [-45, 180]
        );
        assert_eq!(
            control.approach(
                [10., 100.],
                100.,
                false,
                Correction::Direct { overran: false },
                shift
            ),
            [-78, 260]
        );
    }

    #[test]
    fn a_split_diagonal_hits_the_original_endpoint_without_rounding_drift() {
        let limits = [460, 260].map(|n| NonZeroU32::new(n).unwrap());
        for move_by in [[-943, 781], [220, -973], [1861, 20], [7, 4], [0, 0]] {
            let mut total = [0; 2];
            for [x, y] in reticle_chunks(move_by, limits) {
                assert!(x.abs() <= 460 && y.abs() <= 260 && (x != 0 || y != 0));
                total[0] += x;
                total[1] += y;
            }
            assert_eq!(total, move_by);
        }
    }

    #[test]
    fn suspicious_gains_require_independent_confirmation_in_the_expected_direction() {
        let mut cal = ReticleCalibration::default();
        let sample = |sent, travel, direct| GainObservation {
            sent,
            travel,
            flick: true,
            direct,
            red: false,
        };
        let gains = [3.2; 2];
        assert_eq!(
            cal.learn(gains, sample([300, 200], [60, 100], true)),
            [None; 2]
        );
        // A short travel invalidates the Y sample. A tiny input keeps X.
        assert_eq!(
            cal.learn(gains, sample([20, 120], [5, 4], false)),
            [None; 2]
        );
        let learned = cal.learn(gains, sample([150, -160], [30, -80], false));
        assert!((learned[0].unwrap() - 4.64).abs() < 1e-12);
        assert_eq!(learned[1], None);
        assert_eq!(
            cal.learn(gains, sample([150, -160], [30, -80], false)),
            [None; 2]
        );
    }
}
