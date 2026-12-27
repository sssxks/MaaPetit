//! Fish-relative response in recognition pixels. X regresses on perspective
//! per count, Y on the planned midpoint height. Each cast supplies at most
//! one observation per axis.
const COUPLING: f64 = 0.5;
const Y_SHAPE: f64 = -0.55;

// Python's ** 2 uses the platform pow. Strength reduction to x*x can
// change N_eff or the mass of a rescaled fit across a confidence boundary.
fn square(x: f64) -> f64 {
    x.powf(std::hint::black_box(2.0))
}

// Compensate the rounded squares and sums, then correct the square root.
// Chaining two rounded hypots shifts the change detector's 3-sigma boundary.
pub(super) fn norm<const N: usize>(values: [f64; N]) -> f64 {
    let max = values.iter().fold(0_f64, |m, v| m.max(v.abs()));
    if max.is_infinite() {
        return max;
    }
    if values.iter().any(|v| v.is_nan()) {
        return f64::NAN;
    }
    if max == 0. {
        return 0.;
    }
    let exponent = ((max.to_bits() >> 52) as i32 - 1023).clamp(-1022, 1022);
    let scale = f64::from_bits(((1023 - exponent) as u64) << 52);
    let mut sum = 0.;
    let mut error = 0.;
    for v in values {
        let x = v * scale;
        let sq = x * x;
        let next = sum + sq;
        error += x.mul_add(x, -sq);
        error += if sum >= sq {
            (sum - next) + sq
        } else {
            (sq - next) + sum
        };
        sum = next;
    }
    let root = sum.sqrt();
    (root + ((-root).mul_add(root, sum) + error) / (2. * root)) / scale
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlickDirection {
    X,
    Y,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlickSample {
    pub u: i64,
    pub d: f64,
    pub z: f64,
    pub expected: f64,
    pub sigma: f64,
    pub direct: bool,
    pub frame_span: f64,
    pub perspective: f64,
    /// Optional host weighting (six-pond calibration slows subsequent learning).
    pub quality_override: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlickFitError {
    ZeroDivision,
    Overflow,
}

impl FlickSample {
    pub fn quality(&self) -> f64 {
        self.quality_override
            .unwrap_or_else(|| Self::measurement_quality(self.expected, self.sigma))
    }
    pub fn measurement_quality(expected: f64, sigma: f64) -> f64 {
        let travel = square(expected);
        travel / (travel + square(sigma))
    }
}

/// Sufficient statistics for weighted D/u on [1,z]. Only X stores the
/// second response moment, which also sets the scale of its ridge.
#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlickAxis {
    pub weight: f64,
    pub weight_sq: f64,
    pub az: f64,
    pub azz: f64,
    pub b: f64,
    pub bz: f64,
    pub residual_scale: f64,
    pub accepted_casts: u64,
    pub x_second: f64,
}

impl FlickAxis {
    pub fn effective(&self) -> f64 {
        if self.weight_sq == 0. {
            0.
        } else {
            square(self.weight) / self.weight_sq
        }
    }

    fn spread(&self, mean: f64) -> f64 {
        (self.azz - mean * self.az).max(0.)
    }
    fn ridge(&self) -> f64 {
        self.x_second / (12. * self.accepted_casts as f64)
    }

    pub fn coupling(&self) -> f64 {
        if self.x_second == 0. {
            return COUPLING;
        }
        let mean = self.az / self.weight;
        let spread = self.spread(mean);
        // Centering eliminates device response. Shrink toward the prior
        // when perspective and horizontal input are collinear.
        let delta = (self.bz - mean * self.b - COUPLING * spread) / (spread + self.ridge());
        // Python max(lower, NaN) retains the lower bound.
        if delta.is_nan() {
            -0.5
        } else {
            (COUPLING + delta).clamp(-0.5, 2.5)
        }
    }

    /// Pixels per count and prediction uncertainty.
    pub fn predict(&self, z: f64) -> (f64, f64) {
        if self.weight == 0. {
            return (1. / 3.2, f64::INFINITY);
        }
        let mean = self.az / self.weight;
        let center = self.b / self.weight;
        let spread = self.spread(mean);
        let (response, leverage) = if self.x_second != 0. {
            (
                center - self.coupling() * mean,
                square(mean) / (spread + self.ridge()),
            )
        } else {
            // One observation of uniform height variance. Preserve the
            // response at the observed mean even with just one height.
            let dz = z - mean;
            let unit = self.weight / self.accepted_casts as f64;
            let information = spread + unit / 12.;
            let leverage = unit * dz * dz / information;
            let prior = Y_SHAPE * center / (1. + Y_SHAPE * mean);
            let slope = (self.bz - mean * self.b + unit / 12. * prior) / information;
            let response = center + slope * dz / (1. + leverage).sqrt();
            (if response > 0. { response } else { center }, leverage)
        };
        (
            response,
            self.residual_scale * (1. / self.weight + leverage).sqrt(),
        )
    }

    pub fn confidence(&self, z: f64) -> u8 {
        let (pred, error) = self.predict(z);
        let n = self.effective();
        if n < 2. || self.weight < 1. || error > pred / 4. {
            0
        } else if n >= 3. && self.weight >= 2. && error < pred / 10. {
            2
        } else {
            1
        }
    }

    /// Huber weighting begins only after two effective observations.
    /// Input leverage saturates at one even for long commands.
    pub fn update(
        &mut self,
        s: &FlickSample,
        z: f64,
        direction: FlickDirection,
    ) -> Result<f64, FlickFitError> {
        if s.u == 0 {
            return Err(FlickFitError::ZeroDivision);
        }
        let (mut pred, uncertainty) = self.predict(z);
        let u = s.u as f64;
        let horizontal = direction == FlickDirection::X;
        let z = if horizontal {
            let x = s.perspective / u;
            pred += self.coupling() * x;
            x
        } else {
            z
        };
        let value = s.d / u;
        let noise = s.sigma / u.abs();
        let residual = if self.weight != 0. {
            (value - pred).abs()
        } else {
            noise
        };
        let huber = if residual != 0. && self.effective() >= 2. {
            let scale = norm([noise.max(self.residual_scale), uncertainty]);
            (1.345 * scale / residual).min(1.)
        } else {
            1.
        };
        let travel = square(s.expected);
        let noise_sq = square(s.sigma);
        if (travel.is_infinite() && s.expected.is_finite())
            || (noise_sq.is_infinite() && s.sigma.is_finite())
        {
            return Err(FlickFitError::Overflow);
        }
        let denominator = travel + s.frame_span * s.sigma;
        if denominator == 0. || travel + noise_sq == 0. {
            return Err(FlickFitError::ZeroDivision);
        }
        let leverage = travel / denominator;
        let w = s.quality_override.unwrap_or(travel / (travel + noise_sq)) * huber * leverage;
        if self.weight + w == 0. {
            return Err(FlickFitError::ZeroDivision);
        }
        let count = self
            .accepted_casts
            .checked_add(1)
            .ok_or(FlickFitError::Overflow)?;
        if horizontal {
            self.x_second += w * value * value;
        }
        self.weight += w;
        self.weight_sq += w * w;
        self.az += w * z;
        self.azz += w * z * z;
        self.b += w * value;
        self.bz += w * value * z;
        self.residual_scale +=
            w / self.weight * (noise.max(residual * huber) - self.residual_scale);
        self.accepted_casts = count;
        Ok(w)
    }

    pub fn rescaled(&self, ratio: f64) -> Self {
        // Retain at most one observation of mass without changing N_eff.
        // On X, perspective/count and travel/count scale together.
        let f = 1. / self.weight.max(1.);
        let r = if self.x_second != 0. { ratio } else { 1. };
        Self {
            weight: self.weight * f,
            weight_sq: self.weight_sq * f * f,
            az: self.az * f * r,
            azz: self.azz * f * r * r,
            b: self.b * f * ratio,
            bz: self.bz * f * ratio * r,
            residual_scale: self.residual_scale * ratio,
            accepted_casts: self.accepted_casts,
            x_second: self.x_second * f * r * r,
        }
    }

    /// Validate a nonempty cached fit, including joint PSD of the X moments.
    pub fn valid(&self, direction: FlickDirection) -> bool {
        let w = self.weight;
        let n = self.accepted_casts as f64;
        if ![
            w,
            self.weight_sq,
            self.az,
            self.azz,
            self.b,
            self.bz,
            self.residual_scale,
            self.x_second,
        ]
        .into_iter()
        .all(f64::is_finite)
            || n < 1.
            || w <= 0.
            || w > n
            || self.weight_sq <= 0.
            || self.weight_sq > w
            || !(1. - 1e-10..=n * (1. + 1e-10)).contains(&self.effective())
            || self.azz < 0.
            || square(self.az) > w * self.azz * (1. + 1e-12)
            || self.residual_scale <= 0.
        {
            return false;
        }
        match direction {
            FlickDirection::Y => {
                if self.x_second != 0.
                    || self.azz > w / 4.
                    || self.b <= 0.
                    || self.bz.abs() > self.b * (0.5 + 1e-12)
                {
                    return false;
                }
            }
            FlickDirection::X => {
                let spread = self.azz - square(self.az) / w;
                let variance = self.x_second - square(self.b) / w;
                let cov = self.bz - self.az * self.b / w;
                if self.x_second <= 0.
                    || ![spread, variance, cov, self.azz * self.x_second]
                        .into_iter()
                        .all(f64::is_finite)
                    || variance < -1e-12 * self.x_second
                    || square(cov) > (spread * variance).max(0.) + 1e-12 * self.azz * self.x_second
                    || self.predict(0.).0 <= 0.
                {
                    return false;
                }
            }
        }
        let close = |a: f64, b: f64, rel: f64, abs: f64| {
            a == b
                || (a.is_finite()
                    && b.is_finite()
                    && (a - b).abs() <= (rel * a.abs().max(b.abs())).max(abs))
        };
        if close(self.az * self.az, w * self.azz, 1e-12, 0.)
            && !close(self.bz, self.b * (self.az / w), 1e-10, 1e-14 * self.b)
        {
            return false;
        }
        [-0.5, 0., 0.5].into_iter().all(|z| {
            let (p, e) = self.predict(z);
            [p, e, 1. / p, 1280. * p, 1280. / p]
                .into_iter()
                .all(f64::is_finite)
        })
    }
}

impl FlickDirection {
    const BOTH: [Self; 2] = [Self::X, Self::Y];
    fn height(self, z: f64) -> f64 {
        match self {
            Self::X => 0.,
            Self::Y => z,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FlickObservation {
    pub frame_id: i64,
    pub captured_at: f64,
    pub track_epoch: i64,
    pub reticle_xy: [f64; 2],
    pub fish_xy: [f64; 2],
    pub red: bool,
    pub association_valid: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct FlickMotion {
    pub before: FlickObservation,
    pub sent: [i64; 2],
    pub aim_y: f64,
    pub frame_h: f64,
    pub vertical_scale: f64,
    pub expected: [f64; 2],
    pub direct: bool,
    pub probing: bool,
    pub retry: bool,
    /// Fish speed known before sending the command.
    pub speed: [f64; 2],
    pub perspective: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlickSkip {
    Discontinuous,
    RedOrProbe,
    ZeroScale,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlickMeasurement {
    pub sample: FlickSample,
    pub predicted: f64,
    pub valid: bool,
    pub selected: bool,
}

/// Frozen for one cast. Arrays are always [X,Y]; z is the planned height
/// of each individual command. The caller owns the pending motion.
#[derive(Clone, Default, Debug)]
pub struct FlickTrial {
    pub frozen: [FlickAxis; 2],
    pub uncertain: [bool; 2],
    pub best: [Option<FlickSample>; 2],
}

impl FlickTrial {
    pub fn normalized_z(y_norm: f64) -> f64 {
        if y_norm.is_nan() {
            0.5
        } else {
            0.5 - y_norm.clamp(0., 1.)
        }
    }
    pub fn plan_z(start_y: f64, aim_y: f64, frame_h: f64) -> f64 {
        Self::normalized_z((start_y + aim_y) / (2. * frame_h))
    }

    pub fn gain(&self, axis: FlickDirection, z: f64) -> f64 {
        1. / self.frozen[axis as usize].predict(axis.height(z)).0
    }

    pub fn confidence(&self, axis: FlickDirection, z: f64) -> u8 {
        if self.uncertain[axis as usize] {
            0
        } else {
            self.frozen[axis as usize].confidence(axis.height(z))
        }
    }

    pub fn perspective(
        &self,
        start_x: f64,
        aim_x: f64,
        dy: i64,
        scale: f64,
        frame_w: f64,
        z: f64,
    ) -> f64 {
        if dy == 0 || self.frozen.iter().any(|a| a.weight == 0.) {
            return 0.;
        }
        ((start_x + aim_x) / (2. * frame_w) - 0.5) * dy as f64 * scale
            / self.gain(FlickDirection::Y, z)
    }

    /// Compare fish-relative motion, cancelling camera translation. Only
    /// directness then measurement quality may displace an earlier sample.
    pub fn settle(
        &mut self,
        m: &FlickMotion,
        after: &FlickObservation,
    ) -> Result<[Option<FlickMeasurement>; 2], FlickSkip> {
        let a = &m.before;
        let dt = after.captured_at - a.captured_at;
        if !a.association_valid
            || !after.association_valid
            || a.track_epoch != after.track_epoch
            || dt <= 0.
            || after.frame_id <= a.frame_id
        {
            return Err(FlickSkip::Discontinuous);
        }
        if a.red || after.red || m.probing || m.retry {
            return Err(FlickSkip::RedOrProbe);
        }
        if m.frame_h == 0. || (m.sent[1] != 0 && m.vertical_scale == 0.) {
            return Err(FlickSkip::ZeroScale);
        }
        let z = Self::plan_z(a.reticle_xy[1], m.aim_y, m.frame_h);
        Ok(FlickDirection::BOTH.map(|axis| {
            let i = axis as usize;
            let u = m.sent[i];
            if u == 0 {
                return None;
            }
            let scale = if i == 1 { m.vertical_scale } else { 1. };
            let d = ((after.reticle_xy[i] - after.fish_xy[i]) - (a.reticle_xy[i] - a.fish_xy[i]))
                / scale;
            let perspective = if i == 0 && m.sent[1] != 0 {
                m.perspective
            } else {
                0.
            };
            let sample = FlickSample {
                u,
                d,
                z,
                expected: m.expected[i] / scale,
                sigma: norm([2., m.speed[i] * dt]) / scale,
                direct: m.direct,
                frame_span: m.frame_h / scale,
                perspective,
                quality_override: None,
            };
            let passive = self.frozen[i].coupling() * perspective;
            let predicted = u as f64 * self.frozen[i].predict(axis.height(z)).0 + passive;
            let rejected =
                (d - passive) * u as f64 <= 0. || !d.is_finite() || sample.quality() == 0.;
            let valid = !rejected;
            let selected = valid
                && self.best[i].is_none_or(|old| {
                    (sample.direct, sample.quality()) > (old.direct, old.quality())
                });
            if selected {
                self.best[i] = Some(sample);
            }
            Some(FlickMeasurement {
                sample,
                predicted,
                valid,
                selected,
            })
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlickChange {
    Cold,
    Stable,
    Suspect,
    Candidate,
    Confirmed,
}

#[derive(Clone, Copy, Debug)]
pub struct FlickReport {
    pub change: FlickChange,
    pub weight: f64,
    /// Effective count before the update, after any promotion.
    pub effective: f64,
    pub updated: bool,
    pub error: Option<FlickFitError>,
}

type Evidence = (f64, f64, i64);
const HISTORY: usize = 6;

/// Independent casts before robust weighting: log response ratio, height,
/// signed command. A candidate is provisional until a later success.
#[derive(Clone, Default, Debug)]
pub struct FlickChangeDetector {
    history: [Evidence; HISTORY],
    len: usize,
    pub candidate: Option<FlickAxis>,
}

impl FlickChangeDetector {
    pub fn evidence(&self) -> &[Evidence] {
        &self.history[..self.len]
    }
    pub fn from_evidence(evidence: &[Evidence], candidate: Option<FlickAxis>) -> Self {
        let tail = &evidence[evidence.len().saturating_sub(HISTORY)..];
        let mut detector = Self {
            candidate,
            len: tail.len(),
            ..Self::default()
        };
        detector.history[..tail.len()].copy_from_slice(tail);
        detector
    }

    fn median(&self) -> f64 {
        let mut ratios = self.history.map(|e| e.0);
        ratios[..self.len].sort_unstable_by(f64::total_cmp);
        let mid = self.len / 2;
        if self.len % 2 == 1 {
            ratios[mid]
        } else {
            (ratios[mid - 1] + ratios[mid]) / 2.
        }
    }

    pub fn observe(
        &mut self,
        axis: &FlickAxis,
        s: &FlickSample,
        z: f64,
        success: bool,
    ) -> FlickChange {
        use FlickChange::*;
        if axis.effective() < 2. {
            return Cold;
        }
        let (pred, err) = axis.predict(z);
        let measured = (s.d - axis.coupling() * s.perspective) / s.u as f64;
        if measured <= 0. {
            return Suspect;
        }
        let q = (measured / pred).ln();
        let tolerance = 3. * norm([s.sigma / (s.u as f64).abs(), err, axis.residual_scale]) / pred;
        if let Some(candidate) = self.candidate {
            let proposed = candidate.predict(z).0;
            if (measured / proposed).ln().abs() <= tolerance {
                if !success {
                    return Candidate;
                }
                if q.abs() > tolerance {
                    return Confirmed;
                }
            }
            self.candidate = None;
        }
        if q.abs() <= tolerance {
            self.len = 0;
            return Stable;
        }
        if self.len > 0 && (q - self.median()).abs() > tolerance {
            self.len = 0;
        }
        if self.len == HISTORY {
            self.history.copy_within(1.., 0);
            self.len -= 1;
        }
        self.history[self.len] = (q, s.z, s.u);
        self.len += 1;
        // Both directions at one height can still be a local bias.
        if self.len >= 3 {
            let mut low = s.z;
            let mut high = s.z;
            let mut reversed = false;
            for &(_, height, u) in self.evidence() {
                low = low.min(height);
                high = high.max(height);
                reversed |= (u > 0) != (s.u > 0);
            }
            if reversed && high - low >= 0.1 {
                self.candidate = Some(axis.rescaled(self.median().exp()));
                self.len = 0;
                return Candidate;
            }
        }
        Suspect
    }
}

#[derive(Clone, Default, Debug)]
pub struct FlickModel {
    pub axes: [FlickAxis; 2],
    pub detectors: [FlickChangeDetector; 2],
}

impl FlickModel {
    pub fn snapshot(&self) -> FlickTrial {
        FlickTrial {
            frozen: std::array::from_fn(|i| self.detectors[i].candidate.unwrap_or(self.axes[i])),
            uncertain: self
                .detectors
                .each_ref()
                .map(|d| d.candidate.is_some() || !d.evidence().is_empty()),
            best: [None; 2],
        }
    }

    /// Failed casts can establish a candidate but never update the fit.
    /// Commit once per cast, even when several motions settled successfully.
    pub fn commit(&mut self, trial: &FlickTrial, success: bool) -> [Option<FlickReport>; 2] {
        FlickDirection::BOTH.map(|direction| {
            let i = direction as usize;
            let sample = trial.best[i]?;
            let z = direction.height(sample.z);
            let axis = &mut self.axes[i];
            let detector = &mut self.detectors[i];
            let change = detector.observe(axis, &sample, z, success);
            if change == FlickChange::Confirmed
                && let Some(candidate) = detector.candidate.take()
            {
                *axis = candidate;
            }
            let mut report = FlickReport {
                change,
                weight: 0.,
                effective: axis.effective(),
                updated: false,
                error: None,
            };
            if success && change != FlickChange::Candidate {
                let mut updated = *axis;
                let weight = match updated.update(&sample, z, direction) {
                    Ok(w) => w,
                    Err(error) => {
                        report.error = Some(error);
                        return Some(report);
                    }
                };
                if updated.x_second != 0. {
                    let mean = updated.az / updated.weight;
                    if mean.is_finite() && square(mean).is_infinite() {
                        report.error = Some(FlickFitError::Overflow);
                        return Some(report);
                    }
                }
                if updated.predict(z).0 > 0. {
                    *axis = updated;
                    report.weight = weight;
                    report.updated = true;
                }
            }
            Some(report)
        })
    }
}

#[cfg(test)]
mod tests;
