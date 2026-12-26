//! Attribute intervals between decisions to the last issued command.
//! These are wall-clock exposures, not CPU times or distances travelled.
use super::Session;
use petit_task::Command;
use serde::Serialize;

enum Phase {
    Walk,
    Pan,
    Track,
    Recover,
    Turn,
    Eat,
    Hidden,
    Observe,
}

#[derive(Default, Serialize)]
pub(super) struct Search {
    frames: u64,
    with_shadows: u64,
    walk_ms: u64,
    pan_ms: u64,
    track_ms: u64,
    recover_ms: u64,
    turn_ms: u64,
    eat_ms: u64,
    hidden_ms: u64,
    observe_ms: u64,
    #[serde(skip)]
    active: Option<(u64, Phase)>,
}

impl Search {
    pub(super) fn pause(&mut self, now: u64) {
        let Some((since, phase)) = self.active.take() else {
            return;
        };
        let counter = match phase {
            Phase::Walk => &mut self.walk_ms,
            Phase::Pan => &mut self.pan_ms,
            Phase::Track => &mut self.track_ms,
            Phase::Recover => &mut self.recover_ms,
            Phase::Turn => &mut self.turn_ms,
            Phase::Eat => &mut self.eat_ms,
            Phase::Hidden => &mut self.hidden_ms,
            Phase::Observe => &mut self.observe_ms,
        };
        *counter = counter.saturating_add(now.saturating_sub(since));
    }
}

impl Session {
    /// Start opt-in counters on the first call. Subsequent snapshots are
    /// cumulative so a dropped log message cannot lose an interval.
    pub fn search_profile(&mut self) -> &impl Serialize {
        self.profile.get_or_insert_default()
    }

    pub(super) fn record_scan(&mut self, now: u64, ready: bool, fish: bool, cmd: Command) {
        let Some(stats) = &mut self.profile else {
            return;
        };
        stats.pause(now);
        stats.frames += 1;
        stats.with_shadows += u64::from(fish);
        let phase = match cmd {
            Command::Stop => return,
            Command::Eat => Phase::Eat,
            Command::Turn(_) => Phase::Turn,
            _ if !ready => Phase::Hidden,
            _ if self.approach.is_some() || self.task.confirming_target() => Phase::Track,
            Command::Walk(..) if self.recovery.is_some() => Phase::Recover,
            Command::Walk(..) if self.camera.point.is_some() => Phase::Pan,
            Command::Walk(..) => Phase::Walk,
            _ => Phase::Observe,
        };
        stats.active = Some((now, phase));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_task::Run;

    #[test]
    fn count_only_scan_intervals_and_keep_the_same_clock_across_snapshots() {
        let mut session = Session::continuous(Run::island());
        let _ = session.search_profile();
        session.record_scan(140, true, false, Command::Walk([-1., 0.], false));
        session.record_scan(540, true, false, Command::Turn(60.));
        let _ = session.search_profile();
        session.record_scan(870, false, false, Command::Settle);
        session.profile.as_mut().unwrap().pause(1230);
        session.record_scan(21300, true, true, Command::Eat);
        session.record_scan(22600, false, false, Command::Stop);
        let stats = session.profile.unwrap();
        assert_eq!(stats.walk_ms, 400);
        assert_eq!(stats.turn_ms, 330);
        assert_eq!(stats.hidden_ms, 360);
        assert_eq!(stats.eat_ms, 1300);
        assert_eq!((stats.frames, stats.with_shadows), (5, 1));
    }
}
