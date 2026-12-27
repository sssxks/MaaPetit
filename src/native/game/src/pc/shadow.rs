//! Learn detector cutoffs from patrol, verification and cast evidence.
//! Missing a bite is never negative evidence about a detected shadow.
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct ShadowSensitivity {
    scale: f64,
    biases: BTreeMap<String, f64>,
    hit_count: u32,
    false_positives: u32,
    streak: Option<(String, u8)>,
    last_activity: Option<f64>,
    last_relax: Option<f64>,
}

impl Default for ShadowSensitivity {
    fn default() -> Self {
        Self::new(1.)
    }
}

impl ShadowSensitivity {
    pub const MIN: f64 = 0.78;
    pub const MAX: f64 = 1.35;
    pub const GOLD_MIN: f64 = 0.85;
    pub fn new(scale: f64) -> Self {
        Self {
            scale: scale.clamp(Self::MIN, Self::MAX),
            biases: BTreeMap::new(),
            hit_count: 0,
            false_positives: 0,
            streak: None,
            last_activity: None,
            last_relax: None,
        }
    }

    pub fn global(&self) -> f64 {
        self.scale
    }

    pub fn biases(&self) -> &BTreeMap<String, f64> {
        &self.biases
    }

    pub fn hits(&self) -> u32 {
        self.hit_count
    }

    pub fn false_positives(&self) -> u32 {
        self.false_positives
    }

    pub fn streak(&self) -> u8 {
        self.streak.as_ref().map_or(0, |(_, n)| *n)
    }

    pub fn scale(&self, branch: &str) -> f64 {
        // The optical gold branch is less reliable in bright light.
        // The learned gold detector has its own confidence floor.
        let min = if branch == "gold" {
            Self::GOLD_MIN
        } else {
            Self::MIN
        };
        let bias = self.biases.get(branch).copied().unwrap_or(1.);
        (self.scale * bias).clamp(min, Self::MAX)
    }

    pub fn lighting_changed(&mut self) {
        let decay = |v: f64| round4(1. + 0.5 * (v - 1.));
        self.scale = decay(self.scale);
        for bias in self.biases.values_mut() {
            *bias = decay(*bias);
        }
    }

    /// Returns the duration of the dry spell only if a cutoff changed.
    /// Time is monotonic, in seconds. An inland view restarts the clock.
    pub fn patrol(&mut self, now: f64, water: f64, candidates: bool) -> Option<f64> {
        if candidates || water < 0.06 {
            self.last_activity = Some(now);
            self.last_relax = None;
            return None;
        }
        let elapsed = now - *self.last_activity.get_or_insert(now);
        if elapsed < 22. || self.last_relax.is_some_and(|last| now - last < 14.) {
            return None;
        }
        self.last_relax = Some(now);
        let mut changed = self.scale > Self::MIN + 1e-6;
        if changed {
            self.scale = round4(self.scale - 0.06).max(Self::MIN);
        }
        for bias in self.biases.values_mut() {
            if *bias > 1. + 1e-6 {
                *bias = round4(*bias - 0.03).max(1.);
                changed = true;
            }
        }
        changed.then_some(elapsed)
    }

    pub fn verify(&mut self, now: f64, branch: &str, accepted: bool) {
        if accepted {
            self.streak = None;
            self.last_activity = Some(now);
            return;
        }
        match &mut self.streak {
            Some((name, count)) if name == branch => {
                *count += 1;
                if *count == 3 {
                    self.streak = None;
                    self.raise(branch, 0.04, 1.30);
                }
            }
            _ => self.streak = Some((branch.to_owned(), 1)),
        }
    }

    fn raise(&mut self, branch: &str, amount: f64, limit: f64) {
        let bias = self.biases.entry(branch.to_owned()).or_insert(1.);
        *bias = round4(*bias + amount).min(limit);
    }

    pub fn hit(&mut self, now: f64, branch: &str) {
        self.hit_count += 1;
        self.streak = None;
        self.last_activity = Some(now);
        self.last_relax = None;
        if let Some(bias) = self.biases.get_mut(branch)
            && *bias > 1.
        {
            *bias = round4(*bias - 0.04).max(1.);
        }
        if self.scale > 1. {
            self.scale = round4(self.scale - 0.04).max(1.);
        }
    }

    /// A rejected shadow during a cast, before aiming at a different one.
    pub fn reject(&mut self, branch: &str) {
        self.false_positives += 1;
        self.raise(branch, 0.08, Self::MAX);
    }

    /// Only after exhausting the reticle probe. Timeouts, blocked input
    /// and a target leaving the cast range must not tighten detection.
    pub fn missed_probe(&mut self, branch: &str) {
        self.false_positives += 1;
        self.raise(branch, 0.09, Self::MAX);
        if self.scale < 1. {
            self.scale = round4(self.scale + 0.05).min(1.);
        }
    }
}

// A lighting decay can land just below the decimal half step.
// Preserve the rounding direction lost when scaling first rounds to
// e.g. 11187.5 exactly (1.11875 is slightly smaller in binary64).
fn round4(value: f64) -> f64 {
    const SCALE: f64 = 10_000.;
    let scaled = value * SCALE;
    if scaled.fract() == 0.5 {
        let remainder = value.mul_add(SCALE, -scaled);
        if remainder < 0. {
            return scaled.floor() / SCALE;
        }
        if remainder > 0. {
            return scaled.ceil() / SCALE;
        }
    }
    scaled.round_ties_even() / SCALE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sustained_empty_water_relaxes_the_threshold() {
        let mut tuning = ShadowSensitivity::default();
        assert_eq!(tuning.patrol(0., 0.45, false), None);
        assert_eq!(tuning.patrol(30., 0.059, false), None);
        assert_eq!(tuning.patrol(51.9, 0.06, false), None);
        assert_eq!(tuning.patrol(52., 0.06, false), Some(22.));
        assert_eq!(tuning.global(), 0.94);
        assert_eq!(tuning.patrol(65., 0.40, false), None);
        assert_eq!(tuning.patrol(66., 0.40, false), Some(36.));
        assert_eq!(tuning.patrol(80., 0.40, true), None);
        assert_eq!(tuning.patrol(101., 0.40, false), None);
        for i in 1..30 {
            tuning.patrol(110. + i as f64 * 14., 0.40, false);
        }
        assert_eq!(tuning.scale("ai_fish"), 0.78);
        assert_eq!(tuning.scale("gold"), 0.85);
        tuning.missed_probe("ai_gold");
        assert_eq!(tuning.scale("ai_fish"), 0.83);
        assert_eq!(tuning.scale("ai_gold"), 0.83 * 1.09);
    }

    #[test]
    fn three_failures_need_the_same_branch_and_a_hit_reverses_them() {
        let mut tuning = ShadowSensitivity::default();
        for branch in ["ai_gold", "ai_gold", "ai_fish", "ai_fish"] {
            tuning.verify(0., branch, false);
        }
        assert_eq!(tuning.streak(), 2);
        assert_eq!(tuning.scale("ai_fish"), 1.);
        tuning.verify(0.1, "ai_fish", false);
        assert_eq!(tuning.scale("ai_fish"), 1.04);
        assert_eq!(tuning.streak(), 0);
        assert_eq!(tuning.scale("ai_gold"), 1.);
        tuning.hit(2., "ai_fish");
        assert_eq!(tuning.scale("ai_fish"), 1.);
        assert_eq!(tuning.hits(), 1);
        assert_eq!(tuning.false_positives(), 0);
    }

    #[test]
    fn successive_lighting_changes_retain_decimal_rounding_direction() {
        let mut tuning = ShadowSensitivity::new(1.2375);
        tuning.lighting_changed();
        assert_eq!(tuning.global(), 1.1187);
    }
}
