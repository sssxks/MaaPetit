//! A glint across one box can hide the tail without hiding the fish.
use super::{AimFrame, Center, Heading, heading_x};

pub(super) struct Facing {
    heading: Heading,
    first: (u64, f64),
    last: (u64, Center),
    interrupted: bool,
    confirmed: bool,
}

impl Facing {
    /// The vote belongs to one continuous, isolated shadow. A missing fish,
    /// a school or a jump in position breaks the association entirely.
    pub(super) fn observe(previous: Option<Self>, at: u64, frame: &AimFrame<'_>) -> Option<Self> {
        let &[center] = frame.fish else { return None };
        let previous = previous.filter(|prior| {
            let (t, [x, y]) = prior.last;
            (t..=t.saturating_add(220)).contains(&at)
                && (center[0] - x).abs() <= 64.
                && (center[1] - y).abs() <= 64.
        });
        let Some(heading) = frame.heading else {
            let mut prior = previous?;
            // No new vote. Keep the original timestamp so successive
            // ambiguous frames can never prolong the evidence.
            prior.interrupted = true;
            return Some(prior);
        };
        let mut vote = Self {
            heading,
            first: (at, center[0]),
            last: (at, center),
            interrupted: false,
            confirmed: false,
        };
        if let Some(prior) = previous.filter(|p| p.heading == heading) {
            let dt = at - prior.last.0;
            let travel = (center[0] - prior.last.1[0]) * heading_x(heading);
            // After a gap, also require motion in the observed direction.
            if dt >= 15 && ((!prior.interrupted && dt <= 180) || travel >= 3.) {
                vote.first = prior.first;
                vote.confirmed = true;
            }
        }
        Some(vote)
    }

    /// Project only the first sweep. The next observation mixes fish
    /// movement with camera follow, so it needs the drag response instead.
    pub(super) fn opening_lead(&self, age: u64) -> f64 {
        let (start, x) = self.first;
        let (now, [end, _]) = self.last;
        let dt = now.saturating_sub(start);
        let travel = (end - x) * self.direction();
        // Reject the same impossible opening speeds as the tracker.
        if !(95..=300).contains(&dt) || travel < 6. || travel > 0.25 * dt as f64 {
            return 0.;
        }
        // Aim into the first half of the flight. Keep the prediction
        // within the solid ring even when the zoom magnifies travel.
        let horizon = (age.min(120) + 350) as f64;
        (travel * horizon / dt as f64).min(32.)
    }

    pub(super) fn direction(&self) -> f64 {
        if self.confirmed && !self.interrupted {
            heading_x(self.heading)
        } else {
            0.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_a_vote_only_over_a_short_gap_and_matching_travel() {
        let track = |mid: &[Center], at, x, heading| {
            let frame = AimFrame {
                fish: &[[673., 230.]],
                heading: Some(Heading::Left),
                ..Default::default()
            };
            let first = Facing::observe(None, 100, &frame);
            let blank = AimFrame {
                fish: mid,
                ..Default::default()
            };
            let gap = Facing::observe(first, 170, &blank);
            assert_eq!(gap.as_ref().map_or(0., Facing::direction), 0.);
            let last = AimFrame {
                fish: &[[x, 240.]],
                heading: Some(heading),
                ..Default::default()
            };
            Facing::observe(gap, at, &last).unwrap().direction()
        };
        let one = &[[665., 238.]];
        assert_eq!(track(one, 291, 654., Heading::Left), -1.);
        assert_eq!(track(one, 291, 681., Heading::Left), 0.);
        assert_eq!(track(one, 291, 654., Heading::Right), 0.);
        assert_eq!(track(one, 321, 654., Heading::Left), 0.);
        for gap in [&[][..], &[[585., 230.]], &[[665., 238.], [645., 230.]]] {
            assert_eq!(track(gap, 291, 654., Heading::Left), 0.);
        }
    }
}
