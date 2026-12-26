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
    Landing,
    Hidden,
    Observe,
}

// Count the transition from seeing a shadow to getting the rod ready.
// Frames are not unique fish. A failed approach can see the same fish again.
#[derive(Default, Serialize)]
struct Patrol {
    available_frames: u64,
    detected_frames: u64,
    reachable_frames: u64,
    approaches: u64,
    positioned: u64,
    lost: u64,
    movement_checks: u64,
    stalled: u64,
    rearmed: u64,
    hidden_stops: u64,
    landing_hidden_ms: u64,
}

#[derive(Default, Serialize)]
pub(super) struct Search {
    patrol: Patrol,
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
    edge: Corrections,
    tail: Corrections,
    #[serde(skip)]
    active: Option<(u64, Phase)>,
}

#[derive(Default, Serialize)]
struct Corrections {
    casts: u64,
    extra_ms: u64,
    // Only comparable single-shadow observations contribute to distance.
    paired: u64,
    from_px: u64,
    to_px: u64,
}

impl Search {
    pub(super) fn patrol_frame(&mut self, detected: bool, reachable: bool, command: Command) {
        self.patrol.available_frames += 1;
        self.patrol.detected_frames += u64::from(detected);
        self.patrol.reachable_frames += u64::from(reachable);
        self.patrol.approaches += u64::from(matches!(command, Command::Face(_)));
    }

    pub(super) fn positioned(&mut self, ready: bool) {
        if ready {
            self.patrol.positioned += 1;
        } else {
            self.patrol.lost += 1;
        }
    }

    pub(super) fn movement_check(&mut self, stalled: bool) {
        self.patrol.movement_checks += 1;
        self.patrol.stalled += u64::from(stalled);
    }

    pub(super) fn rearm(&mut self) {
        self.patrol.rearmed += 1;
    }
    pub(super) fn correction(
        &mut self,
        tail: bool,
        extra: u64,
        before: [f64; 2],
        after: Option<[f64; 2]>,
    ) {
        let counter = if tail { &mut self.tail } else { &mut self.edge };
        counter.casts += 1;
        counter.extra_ms += extra;
        if let Some([x, y]) = after {
            counter.paired += 1;
            counter.from_px += before[0].hypot(before[1]).round() as u64;
            counter.to_px += x.hypot(y).round() as u64;
        }
    }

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
            Phase::Landing => {
                self.patrol.landing_hidden_ms += now.saturating_sub(since);
                &mut self.hidden_ms
            }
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
        if !ready && self.stick.is_some() {
            stats.patrol.hidden_stops += 1;
        }
        stats.frames += 1;
        stats.with_shadows += u64::from(fish);
        let phase = match cmd {
            Command::Stop => return,
            Command::Eat => Phase::Eat,
            Command::Turn(_) => Phase::Turn,
            _ if !ready && self.task.after_landing() => Phase::Landing,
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
    fn distinguish_unreachable_shadows_from_losing_a_confirmed_approach() {
        let mut session = Session::continuous(Run::island());
        let _ = session.search_profile();
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 81].fill(1);
        let mut scan = |at, ready, fish: &[[f32; 2]]| {
            let command = session.scan(at, ready, &pixels, &mask, fish).unwrap();
            session.input(command);
        };
        scan(0, true, &[[600., 20.]]);
        scan(50, false, &[]);
        scan(150, true, &[]);
        scan(200, true, &[[490., 210.]]);
        scan(250, true, &[[490., 210.]]);
        scan(300, true, &[[490., 210.]]);
        scan(450, true, &[]);
        let stats = session.profile.unwrap();
        assert_eq!(stats.hidden_ms, 100);
        assert_eq!(stats.patrol.hidden_stops, 1);
        assert_eq!(stats.patrol.landing_hidden_ms, 0);
        assert_eq!(stats.patrol.available_frames, 4);
        assert_eq!(stats.patrol.detected_frames, 3);
        assert_eq!(stats.patrol.reachable_frames, 2);
        assert_eq!(stats.patrol.approaches, 1);
        assert_eq!(stats.patrol.lost, 1);
        assert_eq!(stats.patrol.positioned, 0);
    }

    #[test]
    fn a_recenter_records_extra_time_and_only_compares_visible_shadows() {
        let mut profile = Search::default();
        profile.correction(false, 184, [8., -41.5], Some([-3., 4.]));
        profile.correction(false, 223, [30., -20.], None);
        profile.correction(true, 159, [-16., -2.], Some([0., 1.]));
        assert_eq!((profile.edge.casts, profile.edge.extra_ms), (2, 407));
        assert_eq!(
            (
                profile.edge.paired,
                profile.edge.from_px,
                profile.edge.to_px
            ),
            (1, 42, 5)
        );
        assert_eq!((profile.tail.casts, profile.tail.extra_ms), (1, 159));
    }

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
