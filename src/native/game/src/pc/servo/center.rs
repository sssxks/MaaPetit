//! Fine adjustments after a solid reticle has been verified against a fish.
#[derive(Clone, Copy, Debug)]
pub struct Centering {
    pub thresholds: [f64; 2],
    /// A pond cast can use its entire correction in a single move.
    pub pond_scale: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug)]
pub enum CenterTarget {
    Untracked,
    Stationary,
    Moving([f64; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CenterNudge {
    Keep,
    KeepMoving,
    Move { offset: [f64; 2], fraction: f64 },
}

impl CenterNudge {
    fn step([x, y]: [f64; 2], fraction: f64) -> Self {
        Self::Move {
            offset: [x * fraction, y * fraction],
            fraction,
        }
    }

    fn bounded(offset: [f64; 2], fraction: f64) -> Self {
        let length = offset[0].hypot(offset[1]);
        Self::step(offset, fraction.min(52. / length.max(1.)))
    }
}

impl Centering {
    pub const SWEEP: Self = Self {
        thresholds: [23., 25.],
        pond_scale: None,
    };
    pub const SEGMENTED: Self = Self {
        thresholds: [17., 18.],
        pond_scale: None,
    };
    const SAFE: f64 = 40.;
    const CLOSE: f64 = 32.;

    fn reference_distance(self, [x, y]: [f64; 2]) -> f64 {
        let [sx, sy] = self.pond_scale.unwrap_or([1., 1.]);
        (x / sx).hypot(y / sy)
    }

    pub fn can_release(self, edge: [f64; 2], plan: CenterNudge) -> bool {
        plan == CenterNudge::KeepMoving
            || edge[0].hypot(edge[1]) < Self::SAFE
            || (self.pond_scale.is_some() && self.reference_distance(edge) <= Self::SAFE)
    }

    pub fn plan(
        self,
        [x, y]: [f64; 2],
        target: CenterTarget,
        earlier: u32,
        pond_lead: Option<[f64; 2]>,
    ) -> CenterNudge {
        use CenterNudge::{Keep, KeepMoving};
        let full = self.pond_scale.is_some();
        if let Some([dx, dy]) = pond_lead
            && (matches!(target, CenterTarget::Moving(_)) || dx != 0. || dy != 0.)
        {
            let aim = [x + dx, y + dy];
            let tolerance = if full { Self::SAFE } else { Self::CLOSE };
            if earlier > 0 || self.reference_distance(aim) <= tolerance {
                return KeepMoving;
            }
            return if full {
                CenterNudge::step(aim, 1.)
            } else {
                CenterNudge::bounded(aim, 0.80)
            };
        }

        let distance = x.hypot(y);
        let [first, second] = self.thresholds;
        if let CenterTarget::Moving([dx, dy]) = target {
            let aim = [x + dx, y + dy];
            let ahead = aim[0].hypot(aim[1]);
            if earlier > 0
                || (distance <= Self::CLOSE && ahead <= Self::CLOSE + 12.)
                || ahead <= first + 8.
            {
                return if distance >= first { KeepMoving } else { Keep };
            }
            return CenterNudge::bounded(aim, 0.80);
        }

        // A tracked fish gets one calibration. An untracked lock can
        // receive a smaller second nudge after a fresh observation.
        let limit = if matches!(target, CenterTarget::Untracked) {
            2
        } else {
            1
        };
        if earlier >= limit {
            return Keep;
        }
        if full {
            return if self.reference_distance([x, y]) < Self::SAFE {
                Keep
            } else {
                CenterNudge::step([x, y], 1.)
            };
        }
        let (threshold, fraction) = if earlier == 0 {
            (first, 0.80)
        } else {
            (second, 0.70)
        };
        if distance < threshold {
            Keep
        } else {
            CenterNudge::bounded([x, y], fraction)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CenterNudge::*;
    use CenterTarget::*;

    #[test]
    fn tracked_fish_has_one_bounded_recheck_and_an_unsafe_offset_stays_held() {
        let plan = Centering::SWEEP;
        assert_eq!(plan.plan([22., 0.], Stationary, 0, None), Keep);
        let Move { offset, fraction } = plan.plan([60., 80.], Stationary, 0, None) else {
            panic!()
        };
        assert_eq!(fraction, 0.52);
        assert!((offset[0].hypot(offset[1]) - 52.).abs() < 1e-8);
        assert_eq!(plan.plan([40., 0.], Stationary, 1, None), Keep);
        assert!(!plan.can_release([40., 0.], Keep));
        assert_eq!(
            plan.plan([30., 0.], Untracked, 1, None),
            Move {
                offset: [21., 0.],
                fraction: 0.7
            }
        );
        assert_eq!(plan.plan([30., 0.], Untracked, 2, None), Keep);
    }

    #[test]
    fn approaching_shadows_and_scaled_pond_intercepts_can_skip_a_move() {
        let plan = Centering::SEGMENTED;
        let near = Moving([-21., 0.]);
        let keep = plan.plan([44., 0.], near, 0, None);
        assert_eq!(keep, KeepMoving);
        assert!(plan.can_release([44., 0.], keep));
        assert_eq!(plan.plan([16., 0.], near, 0, None), Keep);
        let pond = Centering {
            pond_scale: Some([1.2, 1.]),
            ..plan
        };
        assert!(pond.can_release([48., 0.], Keep));
        assert_eq!(pond.plan([55., 0.], near, 0, Some([-7., 0.])), KeepMoving);
        assert_eq!(
            pond.plan([51., 0.], near, 0, Some([11., 0.])),
            Move {
                offset: [62., 0.],
                fraction: 1.
            }
        );
    }
}
