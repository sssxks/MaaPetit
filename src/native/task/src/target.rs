//! One verified target, from aim to recovery or a single local recast.
//! Hosts with adaptive aim can subscribe to intermediate records. The
//! core takes the same decisions when no recorder is attached.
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
    Unconfirmed,
    Loss { has_frame: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reporting {
    Adaptive,
    Summary,
}

pub struct Target {
    reporting: Reporting,
    phase: Action,
    outcome: Outcome,
    recast_used: bool,
}

impl Target {
    pub fn new(retrying_range: bool, reporting: Reporting) -> Self {
        Self {
            reporting,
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
            (Reel, O::Stopped | O::Caught { .. } | O::Unconfirmed | O::Loss { .. }) => Record,
            _ => return Err("unexpected cast observation"),
        };
        self.outcome = outcome;
        if self.phase == Record && self.reporting == Reporting::Summary {
            return self.advance(stopped, false);
        }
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
            Record if self.reporting == Reporting::Adaptive => Adapt,
            Record | Adapt
                if !self.recast_used
                    && matches!(self.outcome, Outcome::Loss { has_frame: true }) =>
            {
                Search
            }
            Record | Adapt => Done,
            SaveLoss => Aim,
            _ => return Err("unexpected cast advancement"),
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
                match self.reporting {
                    Reporting::Adaptive => SaveLoss,
                    Reporting::Summary => Aim,
                }
            }
            _ => return Err("unexpected fish search"),
        };
        Ok(self.phase)
    }
}
