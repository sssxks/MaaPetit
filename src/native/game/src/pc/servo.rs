//! Mouse counts per reference pixel. Keep the two axes independent:
//! vertical travel can be clipped even when horizontal travel is clean.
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

#[cfg(test)]
mod tests {
    use super::*;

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
