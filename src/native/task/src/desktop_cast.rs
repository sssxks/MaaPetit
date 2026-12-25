//! Desktop fishing decisions. Frames, input and telemetry stay with the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Aim,
    Reel,
    Eat,
    Refresh,
    Record,
    Adapt,
    Search,
    SaveLoss,
    Lost,
    Done,
    Stop,
    Deadline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Released,
    Cancelled,
    Stamina,
    Deadline,
    Network,
    Stopped,
    Caught { stopped: bool },
    Loss { has_frame: bool },
}

pub struct DesktopCast {
    phase: Action,
    outcome: Outcome,
    recast_used: bool,
}

impl DesktopCast {
    pub fn new(retrying_range: bool) -> Self {
        Self {
            phase: Action::Aim,
            outcome: Outcome::Released,
            recast_used: retrying_range,
        }
    }

    pub fn recast_used(&self) -> bool {
        self.recast_used
    }

    pub fn counted(&self) -> bool {
        self.phase == Action::Record && self.outcome != Outcome::Cancelled
    }

    pub fn caught(&self) -> bool {
        matches!(self.outcome, Outcome::Caught { .. })
    }

    pub fn observe(&mut self, outcome: Outcome, stopped: bool) -> Result<Action, &'static str> {
        use Action::*;
        use Outcome as O;
        self.phase = match (self.phase, outcome) {
            (Aim, _) if stopped || outcome == O::Stopped => Stop,
            (Aim, O::Released) => Reel,
            (Aim, O::Cancelled) => Record,
            (Aim | Reel, O::Deadline) => Deadline,
            (Aim | Reel, O::Stamina) => Eat,
            (Reel, O::Network) => Done,
            // A stopped reel still used a cast. Release tracking runs before stopping.
            (Reel, O::Stopped | O::Caught { .. } | O::Loss { .. }) => Record,
            _ => return Err("unexpected desktop cast observation"),
        };
        self.outcome = outcome;
        Ok(self.phase)
    }

    pub fn advance(&mut self, stopped: bool, expired: bool) -> Result<Action, &'static str> {
        use Action::*;
        self.phase = match self.phase {
            Aim | Eat if expired => Deadline,
            Search if expired => Done,
            Aim | Eat | Search => self.phase,
            Record if self.outcome == Outcome::Stopped || stopped && !self.caught() => Stop,
            Record if stopped || self.outcome == (Outcome::Caught { stopped: true }) => Done,
            Record => Adapt,
            Adapt
                if !self.recast_used
                    && matches!(self.outcome, Outcome::Loss { has_frame: true }) =>
            {
                Search
            }
            Adapt => Done,
            SaveLoss => Aim,
            _ => return Err("unexpected desktop cast advancement"),
        };
        Ok(self.phase)
    }

    pub fn ate(&mut self, recovered: bool, stopped: bool) -> Result<Action, &'static str> {
        if self.phase != Action::Eat {
            return Err("unexpected recovery");
        }
        self.phase = if stopped {
            Action::Stop
        } else if recovered {
            Action::Refresh
        } else {
            Action::Done
        };
        Ok(self.phase)
    }

    pub fn found(&mut self, found: bool) -> Result<Action, &'static str> {
        use Action::*;
        self.phase = match (self.phase, found) {
            (Refresh, true) => Aim,
            (Refresh, false) => Lost,
            (Search, false) => Done,
            (Search, true) => {
                self.recast_used = true;
                SaveLoss
            }
            _ => return Err("unexpected fish search"),
        };
        Ok(self.phase)
    }
}

#[derive(Default)]
pub struct Escape {
    last: Option<f64>,
    missing: u8,
}

impl Escape {
    pub fn due(&mut self, now: f64, start: f64) -> bool {
        let last = self.last.get_or_insert(start);
        if now - start < 7.5 || now - *last < 0.45 {
            return false;
        }
        *last = now;
        true
    }

    pub fn sample(&mut self, nearby: bool) -> bool {
        self.missing = if nearby {
            0
        } else {
            self.missing.saturating_add(1)
        };
        self.missing >= 3
    }
}

#[derive(Default)]
pub enum Verify {
    #[default]
    Settle,
    Shift,
    Recheck,
    Accepted,
    Rejected,
    Restore,
}

impl Verify {
    pub fn observe(&mut self, matched: bool) -> Result<(), &'static str> {
        use Verify::*;
        *self = match (&*self, matched) {
            (Settle, true) => Shift,
            (Settle, false) => Rejected,
            (Shift | Recheck, true) => Accepted,
            (Shift, false) => Recheck,
            (Recheck, false) => Restore,
            _ => return Err("verification already complete"),
        };
        Ok(())
    }
}
