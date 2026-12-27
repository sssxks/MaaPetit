//! Resolve goals and the one available trip home at safe patrol boundaries.
//! A cast, a turn or a visit can span both the idle and session deadlines.
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub target: u32,
    pub minutes: u32,
    pub idle_minutes: u32,
}

fn minutes(n: u32) -> Duration {
    Duration::from_secs(u64::from(n) * 60)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Goal {
    Catches(u32),
    Time(u32),
}

impl std::fmt::Display for Goal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Goal::Catches(n) => write!(f, "已钓够 {n} 条"),
            Goal::Time(n) => write!(f, "已达到 {n} 分钟"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    Idle(u32),
    LostCoast,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::Idle(n) => write!(f, "连续 {n} 分钟未有鱼获"),
            Problem::LostCoast => f.write_str("未能找到海岸"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Continue,
    Finish(Goal),
    Stop(Problem),
    Visit(Problem),
}

#[derive(PartialEq, Eq)]
enum Visit {
    Ready,
    SeekingShore,
    Used,
}

pub(super) struct Progress {
    limits: Limits,
    dry_since: Instant,
    deadline: Option<Instant>,
    visit: Option<Visit>,
}

impl Limits {
    pub(super) fn start(self, now: Instant, can_visit: bool) -> Progress {
        Progress {
            limits: self,
            dry_since: now,
            deadline: (self.minutes != 0).then(|| now + minutes(self.minutes)),
            visit: can_visit.then_some(Visit::Ready),
        }
    }
}

impl Progress {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub(super) fn goal(&self, now: Instant, catches: u32) -> Option<Goal> {
        if self.limits.target > 0 && catches >= self.limits.target {
            Some(Goal::Catches(self.limits.target))
        } else if self.deadline.is_some_and(|end| now >= end) {
            Some(Goal::Time(self.limits.minutes))
        } else {
            None
        }
    }

    fn idle(&self, now: Instant) -> bool {
        self.limits.idle_minutes > 0
            && now.duration_since(self.dry_since) >= minutes(self.limits.idle_minutes)
    }

    pub(super) fn check(&mut self, now: Instant, catches: u32, lost: bool) -> Decision {
        if let Some(goal) = self.goal(now, catches) {
            return Decision::Finish(goal);
        }
        let problem = if lost {
            Problem::LostCoast
        } else if !self.seeking() && self.idle(now) {
            Problem::Idle(self.limits.idle_minutes)
        } else {
            return Decision::Continue;
        };
        if self.visit == Some(Visit::Ready) {
            self.visit = Some(Visit::SeekingShore);
            Decision::Visit(problem)
        } else {
            Decision::Stop(problem)
        }
    }

    pub(super) fn seeking(&self) -> bool {
        self.visit == Some(Visit::SeekingShore)
    }

    /// A trip triggered by a failed search must not restart the idle
    /// window early. Only an expired window gets a fresh start on arrival.
    pub(super) fn arrived(&mut self, now: Instant) {
        if self.seeking() {
            self.visit = Some(Visit::Used);
            if self.idle(now) {
                self.dry_since = now;
            }
        }
    }

    pub(super) fn caught(&mut self, now: Instant) {
        self.dry_since = now;
        if self.visit.is_some() {
            self.visit = Some(Visit::Ready);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Decision::*;
    use Problem::*;

    const LIMITS: Limits = Limits {
        target: 10,
        minutes: 20,
        idle_minutes: 5,
    };

    #[test]
    fn idle_and_lost_coast_share_one_visit_until_a_confirmed_catch() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut p = LIMITS.start(start, true);
        assert_eq!(p.check(at(299), 0, false), Continue);
        assert_eq!(p.check(at(300), 0, false), Visit(Idle(5)));
        assert_eq!(p.check(at(325), 0, false), Continue);
        p.arrived(at(340));
        assert_eq!(p.check(at(639), 0, false), Continue);
        assert_eq!(p.check(at(640), 0, false), Stop(Idle(5)));
        assert_eq!(p.check(at(641), 0, true), Stop(LostCoast));
        p.caught(at(660));
        assert_eq!(p.check(at(680), 1, true), Visit(LostCoast));
        p.arrived(at(720));
        assert_eq!(p.check(at(960), 1, false), Stop(Idle(5)));
    }

    #[test]
    fn second_failed_search_and_expired_session_never_authorize_a_new_trip() {
        let start = Instant::now();
        let mut p = LIMITS.start(start, true);
        assert_eq!(p.check(start, 0, true), Visit(LostCoast));
        assert_eq!(p.check(start + minutes(1), 0, true), Stop(LostCoast));
        assert_eq!(
            p.check(start + minutes(20), 0, true),
            Finish(Goal::Time(20))
        );
        assert_eq!(
            p.check(start + minutes(20), 10, true),
            Finish(Goal::Catches(10))
        );
        let mut p = LIMITS.start(start, false);
        p.caught(start);
        assert_eq!(p.check(start + minutes(5), 1, false), Stop(Idle(5)));
        assert_eq!(p.check(start, 0, true), Stop(LostCoast));
    }
}
