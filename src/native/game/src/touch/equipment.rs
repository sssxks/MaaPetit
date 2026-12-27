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
}

#[derive(Default)]
enum Step {
    #[default]
    Inspect,
    Opened,
    Selected,
}

#[derive(Default)]
pub(super) struct Equipment {
    since: Option<u64>,
    seen: Option<u64>,
    step: Step,
}

impl Equipment {
    /// The volume panel and NPC speech bubbles can outlast a few scans.
    /// No observation or tap renews this deadline. Only a ready rod resets it.
    pub(super) fn obscured(&mut self, now: u64) -> bool {
        now.saturating_sub(*self.since.get_or_insert(now)) < 6000
    }

    fn observe(&mut self, now: u64, cue: ToolCue) -> (Input, FrameAction) {
        let wait = (Input::Delay(100), FrameAction::None);
        let (point, action, next) = match (&self.step, cue) {
            (Step::Inspect, ToolCue::Other) => ([2198, 535], FrameAction::OpenTools, Step::Opened),
            (Step::Opened, ToolCue::RodInMenu) => {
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
