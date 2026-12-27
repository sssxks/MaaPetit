//! Attribute intervals between decisions to the last issued command.
//! These are wall-clock exposures, not CPU times or distances travelled.
mod passes;
mod samples;
use super::{Session, approach::Sighting};
use petit_hud::OutOfReach;
use petit_task::{Command, Gear};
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
    above: u64,
    below: u64,
    distant: u64,
    land: u64,
    pier: u64,
    invalid: u64,
    unselected: u64,
    skipped_target_frames: u64,
    approaches: u64,
    positioned: u64,
    lost: u64,
    lost_gear: u64,
    lost_shore: u64,
    lost_shadow: u64,
    lost_range: u64,
    lost_match: u64,
    lost_while_facing: u64,
    lost_near_player: u64,
    returned_by_200_ms: u64,
    returned_by_350_ms: u64,
    returned_by_600_ms: u64,
    movement_checks: u64,
    stalled: u64,
    rearmed: u64,
    hidden_stops: u64,
    landing_hidden_ms: u64,
    #[serde(flatten)]
    passes: passes::Passes,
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
    #[serde(skip)]
    missing: Option<Sighting>,
    #[serde(skip)]
    samples: Option<samples::Samples>,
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
    pub(super) fn patrol_frame(
        &mut self,
        now: u64,
        fish: &[[f32; 2]],
        mask: &[u8],
        target: Option<[f32; 2]>,
        command: Command,
    ) {
        let p = &mut self.patrol;
        // Keep a single pending loss. A compatible detection is an
        // opportunity to continue tracking, not proof of fish identity.
        if let Some(last) = self.missing {
            let gap = now.saturating_sub(last.at);
            if gap > 600 {
                self.missing = None;
            } else if let Some(point) = target {
                if last.matches(point) {
                    p.returned_by_200_ms += u64::from(gap <= 200);
                    p.returned_by_350_ms += u64::from(gap <= 350);
                    p.returned_by_600_ms += 1;
                }
                self.missing = None;
            }
        }
        p.passes.observe(now, fish, mask);
        p.available_frames += 1;
        p.approaches += u64::from(matches!(command, Command::Face(_)));
        let Some(&nearest) = fish.first() else { return };
        p.detected_frames += 1;
        if target.is_some() {
            p.reachable_frames += 1;
            return;
        }
        // One reason per rejected frame, using the detector's nearest box.
        // Only recheck it when profiling an unsuccessful selection.
        match petit_hud::water_target(mask, nearest) {
            Err(OutOfReach::Above) => p.above += 1,
            Err(OutOfReach::Below) => p.below += 1,
            Err(OutOfReach::Distant) => p.distant += 1,
            Err(OutOfReach::Land) => p.land += 1,
            Err(OutOfReach::Pier) => p.pier += 1,
            Err(OutOfReach::Invalid) => p.invalid += 1,
            Ok(_) => p.unselected += 1,
        }
    }

    pub(super) fn positioned(&mut self) {
        self.patrol.positioned += 1;
    }

    pub(super) fn lost(
        &mut self,
        gear: Gear,
        shore: bool,
        facing: bool,
        last: Sighting,
        fish: &[[f32; 2]],
        mask: &[u8],
    ) {
        let p = &mut self.patrol;
        p.lost += 1;
        p.lost_while_facing += u64::from(facing);
        if gear != Gear::Ready {
            p.lost_gear += 1;
        } else if !shore {
            p.lost_shore += 1;
        } else if fish.is_empty() {
            p.lost_shadow += 1;
            let [x, y] = last.point;
            p.lost_near_player += u64::from((x * 1280. - 640.).hypot(y * 720. - 420.) < 90.);
            self.missing = Some(last);
        } else if petit_hud::reachable_fish(mask, fish).next().is_none() {
            p.lost_range += 1;
        } else {
            p.lost_match += 1;
        }
    }

    pub(super) fn movement_check(&mut self, stalled: bool) {
        self.patrol.movement_checks += 1;
        self.patrol.stalled += u64::from(stalled);
    }

    pub(super) fn skipped_target(&mut self) {
        self.patrol.skipped_target_frames += 1;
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
    fn stop_backtracking_to_a_repeatedly_lost_shadow_but_follow_another_one() {
        let mut session = Session::continuous(Run::island());
        let _ = session.search_profile();
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 81].fill(1);
        let mut scan = |t, fish: &[[f32; 2]]| {
            let cmd = session.scan(t, true, &pixels, &mask, fish).unwrap();
            session.input(cmd);
            cmd
        };
        scan(0, &[]);
        // At the rock the box returned at x=825..882 every 1–2 s.
        for (t, x) in [(50, 882.), (850, 825.), (1650, 862.)] {
            let fish = [[x, 247.]];
            scan(t, &fish);
            assert!(matches!(scan(t+40,&fish),Command::Walk([dx,_],_) if dx>0.));
            assert!(matches!(scan(t+220,&[]),Command::Walk([dx,_],_) if dx<0.));
        }
        for t in [2070, 2110, 2160] {
            assert!(matches!(scan(t,&[[854.,239.]]),Command::Walk([dx,_],_) if dx<0.));
        }
        let both = [[854., 239.], [450., 210.]];
        scan(2210, &both);
        assert!(matches!(scan(2250,&both),Command::Walk([dx,_],_) if dx< -100.));
        let stats = session.profile.unwrap();
        assert_eq!(stats.patrol.lost, 3);
        assert_eq!(stats.patrol.approaches, 4);
        assert_eq!(stats.patrol.skipped_target_frames, 5);
    }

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
        // Reuse the last beach observation and recheck on the next frame.
        scan(488, true, &[[493., 210.]]);
        let stats = session.profile.unwrap();
        assert_eq!(stats.hidden_ms, 100);
        assert_eq!(stats.patrol.hidden_stops, 1);
        assert_eq!(stats.patrol.landing_hidden_ms, 0);
        assert_eq!(stats.patrol.available_frames, 6);
        assert_eq!(stats.patrol.detected_frames, 4);
        assert_eq!(stats.patrol.reachable_frames, 3);
        assert_eq!(stats.patrol.returned_by_200_ms, 1);
        assert_eq!(stats.patrol.approaches, 1);
        assert_eq!(stats.patrol.above, 1);
        assert_eq!(stats.patrol.lost_shadow, 1);
        assert_eq!(stats.patrol.lost, 1);
        assert_eq!(stats.patrol.positioned, 0);
    }

    #[test]
    fn time_the_first_compatible_sighting_from_the_last_visible_frame() {
        let mask = vec![1; 320 * 192];
        let mut stats = Search::default();
        let last = Sighting {
            at: 250,
            point: [0.5, 0.4],
        };
        let again = [0.55, 0.37];
        for (gap, point) in [
            (200, again),
            (240, again),
            (600, again),
            (601, again),
            (170, [0.8, 0.3]),
        ] {
            stats.lost(Gear::Ready, true, false, last, &[], &mask);
            stats.patrol_frame(390, &[], &mask, None, Command::Wait);
            stats.patrol_frame(
                250 + gap,
                &[[1280. * point[0], 720. * point[1]]],
                &mask,
                Some(point),
                Command::Settle,
            );
            // Do not attribute a second frame, or pick a new target after a rank change.
            stats.patrol_frame(
                270 + gap,
                &[[704., 266.]],
                &mask,
                Some(again),
                Command::Face(again),
            );
        }
        let p = &stats.patrol;
        assert_eq!(p.lost_shadow, 5);
        assert_eq!(p.lost_near_player, 0);
        assert_eq!(
            [
                p.returned_by_200_ms,
                p.returned_by_350_ms,
                p.returned_by_600_ms
            ],
            [1, 2, 3]
        );
    }

    #[test]
    fn count_each_frame_once_even_when_the_nearest_shadow_is_unreachable() {
        let mut stats = Search::default();
        let mut mask = vec![1; 320 * 192];
        mask[64 * 320 + 160] = 2;
        let near = [640., 240.];
        let far = [150., 260.];
        let open = [700., 240.];
        stats.patrol_frame(1, &[near, far], &mask, None, Command::Wait);
        let last = Sighting {
            at: 2,
            point: [0.5, 0.3],
        };
        stats.patrol_frame(
            2,
            &[near, open],
            &mask,
            Some(last.point),
            Command::Face(last.point),
        );
        stats.lost(Gear::Ready, true, false, last, &[far], &mask);
        stats.lost(Gear::Ready, true, true, last, &[far, open], &mask);
        stats.lost(Gear::Ready, false, true, last, &[open], &mask);
        stats.lost(Gear::Unavailable, false, false, last, &[], &[]);
        let p = &stats.patrol;
        assert_eq!(p.detected_frames, 2);
        assert_eq!(p.reachable_frames, 1);
        assert_eq!(p.pier, 1);
        assert_eq!(p.distant, 0);
        assert_eq!(p.lost, 4);
        assert_eq!(
            [p.lost_range, p.lost_match, p.lost_gear, p.lost_shore],
            [1; 4]
        );
        assert_eq!(p.lost_while_facing, 2);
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
