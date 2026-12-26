//! Waiting for a bite and landing one fish. The adapter owns the input clock and the final catch evidence.
//! A disappearing reel can mean either a catch or an escape.

/// The idle tool HUD can linger briefly after release. Three later idle frames
/// indicate a cancelled cast. A bite on the same frame always takes precedence.
pub struct BiteWait {
    timeout_s: f64,
    idle_frames: u8,
    line: Line,
}

enum Line {
    Normal,
    Stray,
    Checking(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum BiteAction {
    Wait,
    Hook,
    Cancelled,
    Timeout,
}

impl BiteWait {
    pub fn new(timeout_s: f64) -> Self {
        Self {
            timeout_s,
            idle_frames: 0,
            line: Line::Normal,
        }
    }

    pub(crate) fn missed_release(&mut self) {
        self.line = Line::Stray;
    }

    /// Keep checking for bites until two clear line observations agree.
    /// A camera stall or ambiguous HUD invalidates the first sighting.
    pub(crate) fn retract_stray(&mut self, elapsed_ms: u64, clear: bool) -> bool {
        if matches!(self.line, Line::Normal) || elapsed_ms < 4000 {
            return false;
        }
        if !clear {
            self.line = Line::Stray;
        } else if let Line::Checking(first) = self.line
            && elapsed_ms.saturating_sub(first) <= 600
        {
            return elapsed_ms.saturating_sub(first) >= 200;
        } else {
            self.line = Line::Checking(elapsed_ms);
        }
        false
    }

    pub fn idle_frames(&self) -> u8 {
        self.idle_frames
    }

    pub fn reset_idle(&mut self) {
        self.idle_frames = 0;
    }

    pub fn check_idle(&self, elapsed_s: f64) -> bool {
        elapsed_s >= 1.8 && elapsed_s < self.timeout_s
    }

    pub fn step(&mut self, elapsed_s: f64, bite: bool, idle: bool) -> BiteAction {
        if elapsed_s >= self.timeout_s {
            return BiteAction::Timeout;
        }
        if bite {
            return BiteAction::Hook;
        }
        if idle && self.check_idle(elapsed_s) {
            self.idle_frames = self.idle_frames.saturating_add(1);
            if self.idle_frames >= 3 {
                return BiteAction::Cancelled;
            }
        } else {
            self.reset_idle();
        }
        BiteAction::Wait
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReelAction {
    Hold,
    Rest,
    Finished,
    NoReel,
    Timeout,
}

/// A release is executed by the host, which must check for idle UI before pressing again.
#[derive(Debug, PartialEq, Eq)]
pub enum Pull {
    Hold,
    RedEntry,
    RedPulse,
    Heartbeat,
}

#[derive(Default)]
pub struct Tension {
    active: bool,
    last_red: Option<f64>,
    events: u32,
}

impl Tension {
    pub fn events(&self) -> u32 {
        self.events
    }
    pub fn active(&self) -> bool {
        self.active
    }

    pub fn clear(&mut self) {
        self.active = false;
    }

    /// All times in seconds. Only sample after the hookset and while the reel is active.
    pub fn sample(
        &mut self,
        now: f64,
        red: bool,
        held: f64,
        pulse: f64,
        heartbeat: Option<f64>,
    ) -> Pull {
        let entry = red && !self.active;
        self.active = red;
        if red {
            if entry && self.last_red.is_none_or(|last| now - last >= 0.35) {
                self.events += 1;
            }
            self.last_red = Some(now);
            if entry && held >= 0.08 {
                return Pull::RedEntry;
            }
            if held >= pulse {
                return Pull::RedPulse;
            }
        } else if heartbeat.is_some_and(|limit| held >= limit) {
            return Pull::Heartbeat;
        }
        Pull::Hold
    }
}

pub const PULSE_MS: u64 = 160;
pub const RELEASE_MS: u64 = 45;

#[derive(Clone, Copy)]
enum EndCue {
    IdleHud,
    MissingWheel(u64),
}

#[derive(Default)]
pub struct Reel {
    pub(crate) heartbeat: Option<std::time::Duration>,
    tension: Tension,
    seen: bool,
    ending: Option<EndCue>,
}

impl Reel {
    pub fn tension(&self) -> &Tension {
        &self.tension
    }
    pub fn tension_mut(&mut self) -> &mut Tension {
        &mut self.tension
    }

    pub fn pending(&self) -> bool {
        self.ending.is_some()
    }
    pub fn resume(&mut self) {
        self.ending = None;
    }

    /// Require a second observation even if no minimum interval is configured.
    /// An idle HUD is positive evidence. A missing wheel can also be an occlusion.
    fn confirm_end(&mut self, cue: EndCue) -> bool {
        use EndCue::*;
        match (self.ending, cue) {
            (Some(IdleHud), IdleHud) => true,
            (Some(MissingWheel(start)), MissingWheel(now)) => now.saturating_sub(start) >= 100,
            _ => {
                self.ending = Some(cue);
                false
            }
        }
    }

    pub fn observe_idle(&mut self, idle: bool) -> bool {
        if idle {
            self.confirm_end(EndCue::IdleHud)
        } else {
            self.resume();
            false
        }
    }

    pub fn update(
        &mut self,
        elapsed: u64,
        visible: bool,
        red: bool,
        held: bool,
        since_input: u64,
    ) -> ReelAction {
        self.update_with_limit(
            elapsed,
            visible,
            red,
            held,
            since_input,
            std::time::Duration::from_secs(30),
        )
    }

    pub(crate) fn update_with_limit(
        &mut self,
        elapsed: u64,
        visible: bool,
        red: bool,
        held: bool,
        since_input: u64,
        limit: std::time::Duration,
    ) -> ReelAction {
        if std::time::Duration::from_millis(elapsed) >= limit {
            return ReelAction::Timeout;
        }
        if visible {
            self.seen = true;
            self.resume();
        } else if self.seen {
            // Ignore transient occlusion, but don't start another press during it.
            if self.confirm_end(EndCue::MissingWheel(elapsed)) {
                return ReelAction::Finished;
            }
            return ReelAction::Rest;
        } else if elapsed >= 2_000 {
            return ReelAction::NoReel;
        }
        if !held {
            return if since_input < RELEASE_MS {
                ReelAction::Rest
            } else {
                ReelAction::Hold
            };
        }
        // On a long fight, repeated red episodes prove the warning is
        // visible. Constant white-line pauses let strong fish undo each
        // pull. Keep the fallback for short fights and red-blind frames.
        let blind = elapsed < 10_000 || self.tension.events() < 2;
        match self.tension.sample(
            elapsed as f64 / 1000.,
            red,
            since_input as f64 / 1000.,
            PULSE_MS as f64 / 1000.,
            self.heartbeat
                .filter(|_| self.seen && blind)
                .map(|d| d.as_secs_f64()),
        ) {
            Pull::Hold => ReelAction::Hold,
            _ => ReelAction::Rest,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Reel, ReelAction::*};

    #[test]
    fn idle_after_cast_is_interruptible_until_third_frame() {
        use super::{
            BiteAction::{Hook, Timeout, Wait},
            BiteWait,
        };
        let mut wait = BiteWait::new(10.);
        for time in [0.3, 0.8, 1.79, 1.8, 1.9] {
            assert_eq!(wait.step(time, false, true), Wait);
        }
        assert_eq!(wait.step(2., false, false), Wait);
        assert_eq!(wait.step(2.1, false, true), Wait);
        assert_eq!(wait.step(2.2, false, true), Wait);
        assert_eq!(wait.step(2.3, true, true), Hook);
        let mut wait = BiteWait::new(10.);
        assert_eq!(wait.step(10., true, false), Timeout);
    }

    #[test]
    fn tension_entry_pulses_and_reentry_share_one_event() {
        use super::{Pull::*, Tension};
        let mut line = Tension::default();
        assert_eq!(line.sample(1., true, 0.08, 0.16, None), RedEntry);
        assert_eq!(line.sample(1.15, true, 0.10, 0.16, None), Hold);
        assert_eq!(line.sample(1.21, true, 0.16, 0.16, None), RedPulse);
        assert_eq!(line.sample(1.29, false, 0.48, 0.16, Some(0.48)), Heartbeat);
        assert_eq!(line.sample(1.43, true, 0.09, 0.16, None), RedEntry);
        assert_eq!(line.events(), 1);
        line.clear();
        assert_eq!(line.sample(2., true, 0.04, 0.04, None), RedPulse);
        assert_eq!(line.events(), 2);
    }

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
    fn idle_requires_consecutive_observations() {
        let mut reel = Reel::default();
        assert!(!reel.observe_idle(true));
        assert!(reel.pending());
        assert!(!reel.observe_idle(false));
        assert!(!reel.pending());
        assert!(!reel.observe_idle(true));
        reel.resume(); // overlay invalidated the first idle frame
        assert!(!reel.observe_idle(true));
        assert!(reel.observe_idle(true));
    }

    #[test]
    fn keep_pulling_on_white_only_after_repeated_red_warnings() {
        let mut r = Reel {
            heartbeat: Some(std::time::Duration::from_millis(480)),
            ..Reel::default()
        };
        assert_eq!(r.update(1100, true, true, true, 120), Rest);
        assert_eq!(r.update(2000, true, false, true, 500), Rest);
        assert_eq!(r.update(10000, true, false, true, 500), Rest);
        assert_eq!(r.update(10200, true, true, true, 120), Rest);
        assert_eq!(r.update(11000, true, false, true, 500), Hold);
        assert_eq!(r.update(11500, true, true, true, 1000), Rest);
        assert_eq!(r.update(11600, true, true, false, 35), Rest);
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
