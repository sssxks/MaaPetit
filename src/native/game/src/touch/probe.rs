//! Sparse diagnostics for long waits. The host stores the measured positions
//! for offline replay. This state has no access to the input controller.
use crate::Escape;
use petit_hud::FishingObservation;

const LIMIT: u8 = 6;

#[derive(Default)]
pub(super) struct Probes {
    escape: Escape,
    total: u8,
    sequence: u8,
}

impl Probes {
    /// Return the index within an uninterrupted run, or zero to skip.
    /// A hidden rod interrupts the sequence but does not restore the budget.
    pub fn next(&mut self, elapsed: u64, hud: FishingObservation, located: bool) -> u8 {
        if self.total == LIMIT {
            return 0;
        }
        let visible = hud.line_out && !hud.bite && !hud.ready && !hud.reel;
        if !visible || !located {
            self.sequence = 0;
        }
        if !self.escape.check_line(elapsed as f64 / 1000., visible) || !located {
            return 0;
        }
        self.total += 1;
        self.sequence += 1;
        self.sequence
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CAST: FishingObservation = FishingObservation {
        line_out: true,
        bite: false,
        ready: false,
        reel: false,
        reel_glare: false,
        red: false,
    };
    #[test]
    fn waits_for_a_reference_and_never_checks_a_visible_hook_or_replenishes_a_hidden_line() {
        let mut probes = Probes::default();
        let hidden = FishingObservation {
            line_out: false,
            ..CAST
        };
        assert_eq!(probes.next(0, hidden, false), 0);
        assert_eq!(probes.next(200, CAST, false), 0);
        assert_eq!(probes.next(7699, CAST, true), 0);
        assert_eq!(probes.next(7701, CAST, true), 1);
        assert_eq!(probes.next(8120, CAST, true), 0);
        assert_eq!(probes.next(8200, CAST, true), 2);
        assert_eq!(probes.next(8400, hidden, true), 0);
        assert_eq!(probes.next(8699, CAST, true), 1);
        assert_eq!(probes.next(9200, CAST, true), 2);
        assert_eq!(probes.next(9700, CAST, true), 3);
        assert_eq!(probes.next(10200, CAST, true), 4);
        assert_eq!(probes.next(10700, CAST, true), 0);
        assert_eq!(probes.next(10800, hidden, true), 0);
        assert_eq!(probes.next(18000, CAST, true), 0);

        let mut second = Probes::default();
        assert_eq!(second.next(100, CAST, false), 0);
        assert_eq!(second.next(7800, CAST, false), 0);
        assert_eq!(
            second.next(8400, FishingObservation { bite: true, ..CAST }, true),
            0
        );
        assert_eq!(second.next(9000, CAST, true), 1);
    }
}
