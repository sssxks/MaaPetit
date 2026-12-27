use super::{Input, Session};
use petit_hud::{Gesture, ToolCue};
use petit_task::{CatchPage, Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameAction {
    None,
    Eat,
    Retract,
    OpenTools,
    SelectRod,
    ConfirmCatch,
    LookDown,
}

#[derive(Default)]
enum Step {
    #[default]
    Inspect,
    Opening {
        retry_at: Option<u64>,
    },
    Selected,
    RestoreView,
}

#[derive(Default)]
pub(super) struct Equipment {
    since: Option<u64>,
    seen: Option<u64>,
    step: Step,
}

impl Equipment {
    /// Some tools enter a different camera mode. After the menu closes,
    /// restore the pitch once, then reobserve before walking or pressing.
    pub(super) fn ready(&mut self) -> bool {
        if matches!(self.step, Step::Selected) {
            self.step = Step::RestoreView;
            return true;
        }
        *self = Self::default();
        false
    }

    /// Bound time spent on unidentified screens or an incomplete switch.
    pub(super) fn obscured(&mut self, now: u64) -> bool {
        now.saturating_sub(*self.since.get_or_insert(now)) < 6000
    }

    fn observe(&mut self, now: u64, cue: ToolCue) -> (Input, FrameAction) {
        let wait = (Input::Delay(100), FrameAction::None);
        let open = |retry_at| {
            (
                [2198, 535],
                FrameAction::OpenTools,
                Step::Opening { retry_at },
            )
        };
        let (point, action, next) = match (&mut self.step, cue) {
            (Step::Inspect, ToolCue::Covered) => {
                // We can still see the game controls. Pause without
                // carrying a previous tap candidate past the obstruction.
                self.since = None;
                self.seen = None;
                return wait;
            }
            (Step::Inspect, ToolCue::Other) => open(Some(now.saturating_add(1500))),
            // A tap during game resume may have no effect. Retry once
            // after two new sightings of a closed selector, never on a
            // timer alone. Even one menu observation disarms the retry.
            (Step::Opening { retry_at: Some(at) }, ToolCue::Other) if now >= *at => open(None),
            (Step::Opening { retry_at }, ToolCue::RodInMenu) => {
                if retry_at.take().is_some() {
                    self.seen = None;
                }
                ([1984, 90], FrameAction::SelectRod, Step::Selected)
            }
            _ => {
                self.seen = None;
                return wait;
            }
        };
        let elapsed = now.saturating_sub(*self.seen.get_or_insert(now));
        if elapsed > 600 {
            self.seen = Some(now);
            return wait;
        }
        if elapsed < 60 {
            return wait;
        }
        self.seen = None;
        self.step = next;
        (tap(point, 280), action)
    }
}

fn tap(point: [i32; 2], settle: u32) -> Input {
    Input::Swipe(Gesture {
        from: point,
        to: point,
        duration: 60,
        hold: 0,
        settle,
    })
}

impl Session {
    /// Never guess that a menu is ours, even if its first item looks
    /// correct. The current session must have opened it from a known tool.
    pub fn frame_input(
        &mut self,
        command: Command,
        now: u64,
        prompt: Option<CatchPage>,
        cue: ToolCue,
    ) -> (Input, FrameAction) {
        let input = self.input(command);
        let action = match command {
            Command::Eat => FrameAction::Eat,
            Command::Retract => FrameAction::Retract,
            Command::Settle if matches!(self.equipment.step, Step::RestoreView) => {
                self.equipment = Equipment::default();
                return (
                    Input::Swipe(Gesture {
                        from: [1380, 225],
                        to: [1380, 905],
                        duration: 310,
                        hold: 0,
                        settle: 190,
                    }),
                    FrameAction::LookDown,
                );
            }
            Command::Settle if self.task.confirm_catch_dialogue(now, prompt) => {
                return (tap([1200, 930], 360), FrameAction::ConfirmCatch);
            }
            Command::Settle
                if self.equipment.since.is_some()
                    && !self.task.after_landing()
                    && (self.task.can_open_menu() || self.task.preparing_cast(now)) =>
            {
                return self.equipment.observe(now, cue);
            }
            _ => FrameAction::None,
        };
        self.equipment.seen = None;
        (input, action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ToolCue::{Other, RodInMenu, Unknown};
    use petit_task::{CastObservation, Mode, Run};

    #[test]
    fn a_covered_world_hud_can_wait_but_never_owns_a_menu() {
        let mut s = Session::continuous(Run::island());
        for (now, cue) in [
            (0, Other),
            (100, ToolCue::Covered),
            (6100, ToolCue::Covered),
            (12000, ToolCue::Covered),
            (12100, RodInMenu),
            (12200, RodInMenu),
            (12300, Other),
        ] {
            let command = s.scan(now, false, &[], &[], &[]).unwrap();
            assert_eq!(
                s.frame_input(command, now, None, cue),
                (Input::Delay(100), FrameAction::None)
            );
        }
        let command = s.scan(12400, false, &[], &[], &[]).unwrap();
        assert_eq!(
            s.frame_input(command, 12400, None, Other).1,
            FrameAction::OpenTools
        );
        let command = s.scan(15000, false, &[], &[], &[]).unwrap();
        s.frame_input(command, 15000, None, ToolCue::Covered);
        assert_eq!(s.scan(18100, false, &[], &[], &[]), Some(Command::Stop));
    }

    #[test]
    fn only_change_once_from_a_confirmed_tool_to_a_confirmed_rod() {
        let mut s = Session::continuous(Run::island());
        for (now, cue, expected) in [
            (0, RodInMenu, FrameAction::None),
            (100, RodInMenu, FrameAction::None),
            (200, Other, FrameAction::None),
            (300, Unknown, FrameAction::None),
            (3100, Other, FrameAction::None),
            (3120, Other, FrameAction::None),
            (3230, Other, FrameAction::OpenTools),
            (3600, Other, FrameAction::None),
            (3700, Other, FrameAction::None),
            (3800, RodInMenu, FrameAction::None),
            (4620, RodInMenu, FrameAction::None),
            (4760, RodInMenu, FrameAction::SelectRod),
            (5200, RodInMenu, FrameAction::None),
            (5400, RodInMenu, FrameAction::None),
        ] {
            let command = s.scan(now, false, &[], &[], &[]).unwrap();
            let (input, action) = s.frame_input(command, now, None, cue);
            assert_eq!(action, expected, "at {now}");
            assert_eq!(
                matches!(input, Input::Swipe(_)),
                action != FrameAction::None
            );
        }
        assert_eq!(s.scan(6000, false, &[], &[], &[]), Some(Command::Stop));
    }

    #[test]
    fn an_unanswered_open_requires_fresh_evidence_and_has_one_retry() {
        let mut s = Session::continuous(Run::island());
        let mut observe = |now, cue| {
            let command = s.scan(now, false, &[], &[], &[]).unwrap();
            s.frame_input(command, now, None, cue).1
        };
        assert_eq!(observe(0, Other), FrameAction::None);
        assert_eq!(observe(100, Other), FrameAction::OpenTools);
        for (time, cue) in [
            (1450, Other),
            (1600, Unknown),
            (1700, Other),
            (1800, Unknown),
            (2000, Other),
        ] {
            assert_eq!(observe(time, cue), FrameAction::None);
        }
        assert_eq!(observe(2100, Other), FrameAction::OpenTools);
        assert_eq!(observe(4100, Other), FrameAction::None);
        assert_eq!(observe(4200, Other), FrameAction::None);
        assert_eq!(observe(4300, RodInMenu), FrameAction::None);
        assert_eq!(observe(4400, RodInMenu), FrameAction::SelectRod);
    }

    #[test]
    fn a_rod_appearing_at_the_deadline_cannot_move_the_camera() {
        let mut s = Session::continuous(Run::timed_island(0, 1).unwrap());
        for (time, cue) in [(0, Other), (100, Other), (500, RodInMenu), (600, RodInMenu)] {
            let command = s.scan(time, false, &[], &[], &[]).unwrap();
            s.frame_input(command, time, None, cue);
        }
        let command = s.scan(1000, true, &[], &[], &[]).unwrap();
        assert_eq!(command, Command::Stop);
        assert_eq!(
            s.frame_input(command, 1000, None, Unknown).1,
            FrameAction::None
        );
    }

    #[test]
    fn wait_for_rod_then_restore_pitch_and_discard_the_old_target() {
        let mut s = Session::new(Run::new(Mode::Single, 0));
        for (now, cue, ready, expected) in [
            (0, Other, false, FrameAction::None),
            (100, Other, false, FrameAction::OpenTools),
            (500, RodInMenu, false, FrameAction::None),
            (600, RodInMenu, false, FrameAction::SelectRod),
            (950, Unknown, false, FrameAction::None),
            (1050, Unknown, true, FrameAction::LookDown),
        ] {
            let obs = CastObservation {
                ready,
                fish: ready,
                ..Default::default()
            };
            let command = s.frame(now, obs, false, 0, false).unwrap();
            assert_eq!(command, Command::Settle);
            let (input, action) = s.frame_input(command, now, None, cue);
            assert_eq!(action, expected);
            if expected == FrameAction::LookDown {
                assert!(matches!(input, Input::Swipe(g) if g.from[1] < g.to[1]));
            }
        }
        let clear = CastObservation {
            ready: true,
            ..Default::default()
        };
        assert_ne!(s.frame(1600, clear, false, 0, false), Some(Command::Aim));
    }

    #[test]
    fn a_covered_cast_waits_for_fresh_gear_and_fish() {
        let mut s = Session::new(Run::new(Mode::Single, 0));
        for now in [0, 2400, 4200] {
            let command = s
                .frame(now, CastObservation::default(), false, 0, false)
                .unwrap();
            assert_eq!(
                s.frame_input(command, now, None, Unknown),
                (Input::Delay(100), FrameAction::None)
            );
        }
        let ready = CastObservation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        assert_eq!(s.frame(4300, ready, false, 0, false), Some(Command::Aim));
    }
}
