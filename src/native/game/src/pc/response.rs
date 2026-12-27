//! Independent response estimates for the adaptive desktop cast.
//! Distances are in the 1280×720 recognition view, gains in mouse units/pixel.
use super::flick::norm;
use super::samples::{Window, sorted_median};

#[derive(Clone, Debug)]
pub struct AxisResponse {
    pub gain: f64,
    pub confirmed: bool,
    pub relative_only: bool,
    pub candidate: Option<f64>,
    pub previous: Option<f64>,
    regions: Vec<Region>,
}

#[derive(Clone, Debug)]
struct Region {
    cell: [i32; 2],
    values: Window<f64, 5>,
}

impl Region {
    fn estimate(&self, [x, y]: [i32; 2]) -> Option<(f64, f64)> {
        let mut history = self.values.clone();
        let values = history.samples_mut();
        if values.len() < 3 {
            return None;
        }
        values.sort_unstable_by(f64::total_cmp);
        if values[values.len() - 1] > values[0] * 1.15 {
            return None;
        }
        let [i, j] = self.cell;
        let distance = norm([
            x as f64 - (i as f64 + 0.5) * 1280. / 3.,
            y as f64 - (j as f64 + 0.5) * 240.,
        ]);
        Some((distance, sorted_median(values)))
    }
}

// Match four-place decimal rounding in persisted calibration. A rounded
// multiplication can land on a half even when the input is just off it.
fn rounded(gain: f64) -> f64 {
    let v = gain * 10_000.;
    let rounded = if v.fract() == 0.5 {
        let error = gain.mul_add(10_000., -v);
        if error > 0. {
            v.ceil()
        } else if error < 0. {
            v.floor()
        } else {
            v.round_ties_even()
        }
    } else {
        v.round_ties_even()
    };
    rounded / 10_000.
}

impl AxisResponse {
    pub const MAX_GAIN: f64 = 40.;
    pub fn new(gain: f64, confirmed: bool, relative_only: bool) -> Self {
        Self {
            gain,
            confirmed,
            relative_only,
            candidate: None,
            previous: None,
            regions: Vec::new(),
        }
    }

    pub fn ready(&self) -> bool {
        self.confirmed && self.candidate.is_none()
    }

    pub fn working_gain(&self) -> f64 {
        // Slow down immediately after an overshoot, limit increases until corroborated.
        self.candidate.map_or(self.gain, |v| v.min(1.6 * self.gain))
    }

    pub fn observe(&mut self, sent: i32, travel: f64, scale: f64, relative: bool) -> bool {
        let units = sent.unsigned_abs();
        if units < 60 || travel.abs() < if units >= 240 { 6. } else { 10. } {
            return false;
        }
        let value = sent as f64 * scale / travel;
        if !(0.5..=Self::MAX_GAIN).contains(&value) {
            return false;
        }
        if self.confirmed && (value - self.gain).abs() <= 0.22 * self.gain {
            let weight = if relative { 0.125 } else { 0.25 };
            self.gain = rounded((1. - weight) * self.gain + weight * value);
        } else {
            // A single noisy sample between two matching ones should not
            // prevent the slow axis from calibrating.
            let matched = [self.candidate, self.previous]
                .into_iter()
                .flatten()
                .find(|&v| (value - v).abs() <= 0.15 * v);
            let Some(other) = matched else {
                self.previous = self.candidate.replace(value);
                return false;
            };
            self.gain = rounded((value + other) * 0.5);
            self.regions.clear();
        }
        self.relative_only = relative;
        self.confirmed = true;
        self.candidate = None;
        self.previous = None;
        true
    }

    pub fn regions(&self) -> impl Iterator<Item = ([i32; 2], &[f64])> {
        self.regions.iter().map(|r| (r.cell, r.values.samples()))
    }

    /// Admit at most one vote per axis from a verified cast.
    pub fn record_region(&mut self, [x, y]: [i32; 2], value: f64) {
        if !self.ready()
            || !value.is_finite()
            || (value - self.gain).abs() > 0.25 * self.gain
            || !(0..1280).contains(&x)
            || !(0..720).contains(&y)
        {
            return;
        }
        let cell = [x * 3 / 1280, y / 240];
        if let Some(region) = self.regions.iter_mut().find(|r| r.cell == cell) {
            region.values.push(value);
        } else {
            let mut values = Window::default();
            values.push(value);
            self.regions.push(Region { cell, values });
        }
    }

    pub fn gain_at(&self, point: [i32; 2]) -> f64 {
        if !self.ready() || self.regions.len() < 2 {
            return self.working_gain();
        }
        let mut near = f64::INFINITY;
        let mut low = f64::INFINITY;
        let mut high = 0_f64;
        let mut total = 0.;
        let mut weight = 0.;
        for (distance, gain) in self.regions.iter().filter_map(|r| r.estimate(point)) {
            near = near.min(distance);
            low = low.min(gain);
            high = high.max(gain);
            let w = 1. / distance.max(80.).powi(2);
            total += w * gain;
            weight += w;
        }
        // Two regions with different responses, one near the reticle.
        if near > 260. || high < low * 1.15 {
            return self.gain;
        }
        ((self.gain + total / weight) * 0.5).clamp(0.85 * self.gain, 1.15 * self.gain)
    }
}

#[cfg(test)]
mod tests {
    use super::AxisResponse;
    #[test]
    fn a_second_witness_can_confirm_the_earlier_gain_after_an_outlier() {
        let mut axis = AxisResponse::new(3.2, false, false);
        assert!(!axis.observe(-240, -18., 1., false));
        assert!(!axis.observe(-240, -40., 1., false));
        assert!(axis.observe(240, 19., 1., false));
        assert_eq!(axis.gain, 12.9825);
        assert!(axis.ready());
        assert!(!axis.observe(240, 60., 1., true));
        assert_eq!(axis.working_gain(), 4.);
        assert!(!axis.ready());
    }

    #[test]
    fn spatial_votes_are_local_bounded_and_discarded_on_recalibration() {
        let mut axis = AxisResponse::new(8., true, false);
        for _ in 0..7 {
            axis.record_region([210, 120], 9.5);
            axis.record_region([210, 600], 6.5);
        }
        assert!(axis.regions().all(|(_, v)| v.len() == 5));
        assert!(axis.gain_at([210, 120]) > 8.);
        assert!(axis.gain_at([210, 600]) < 8.);
        assert_eq!(axis.gain_at([1000, 300]), 8.);
        let mut attempt = axis.clone();
        assert!(!attempt.observe(300, 30., 1., false));
        assert!(attempt.observe(320, 32., 1., false));
        assert_eq!(attempt.regions().count(), 0);
        assert_eq!(axis.regions().count(), 2);
    }
}
