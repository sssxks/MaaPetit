//! One hooked fish. Times are relative to the first press, in milliseconds.
//! A disappearing reel can mean either a catch or an escape.
#[derive(Debug, PartialEq, Eq)]
pub enum ReelAction {
    Hold,
    Rest,
    Finished,
    NoReel,
    Timeout,
}

#[derive(Default)]
pub struct Reel {
    seen: bool,
    missing_since: Option<u64>,
}

impl Reel {
    pub fn update(
        &mut self,
        elapsed: u64,
        visible: bool,
        red: bool,
        held: bool,
        since_input: u64,
    ) -> ReelAction {
        if elapsed >= 30_000 {
            return ReelAction::Timeout;
        }
        if visible {
            self.seen = true;
            self.missing_since = None;
        } else if self.seen {
            // Ignore transient occlusion, but don't start another press during it.
            let start = self.missing_since.get_or_insert(elapsed);
            if elapsed.saturating_sub(*start) >= 100 {
                return ReelAction::Finished;
            }
            return ReelAction::Rest;
        } else if elapsed >= 2_000 {
            return ReelAction::NoReel;
        }
        match held {
            true if red && since_input >= 180 => ReelAction::Rest,
            false if since_input < 45 => ReelAction::Rest,
            _ => ReelAction::Hold,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Reel, ReelAction::*};

    #[test]
    fn pulse_only_under_tension() {
        let mut reel = Reel::default();
        assert_eq!(reel.update(500, true, false, true, 500), Hold);
        assert_eq!(reel.update(610, true, true, true, 610), Rest);
        assert_eq!(reel.update(650, true, true, false, 40), Rest);
        assert_eq!(reel.update(660, true, true, false, 50), Hold);
        assert_eq!(reel.update(720, true, true, true, 60), Hold);
    }

    #[test]
    fn distinguish_missing_hook_from_end_and_transient_loss() {
        let mut reel = Reel::default();
        assert_eq!(reel.update(2000, false, false, true, 2000), NoReel);
        let mut reel = Reel::default();
        assert_eq!(reel.update(800, true, false, true, 800), Hold);
        assert_eq!(reel.update(900, false, false, true, 900), Rest);
        assert_eq!(reel.update(960, true, false, false, 60), Hold);
        assert_eq!(reel.update(1100, false, false, true, 140), Rest);
        assert_eq!(reel.update(1200, false, false, false, 100), Finished);
        assert_eq!(reel.update(30000, true, false, true, 1200), Timeout);
    }
}
