//! Game-specific coordinates and timing for the touch layout.
use petit_hud::navigation::{self, Gesture, Terrain};
use petit_task::{
    coastal_run::{Command, Gear, Run, Scan},
    patrol::Shore,
};

pub struct Session {
    pub task: Run,
    terrain: Terrain,
    walking_since: Option<u64>,
    continuous: bool,
}

impl Session {
    pub fn new(task: Run) -> Self {
        Self {
            task,
            terrain: Terrain::default(),
            walking_since: None,
            continuous: false,
        }
    }

    pub fn continuous(task: Run) -> Self {
        Self {
            continuous: true,
            ..Self::new(task)
        }
    }

    pub fn input(&self, command: Command) -> Input {
        if self.continuous
            && let Command::Walk(dir, false) = command
        {
            // Valid until renewed. An independent host timer cancels a
            // stalled capture or inference, even if no more frames arrive.
            let g = navigation::walk(dir, false);
            return Input::Move {
                from: g.from,
                to: g.to,
                lease_ms: 900,
            };
        }
        input(command)
    }

    pub fn scan(
        &mut self,
        now: u64,
        ready: bool,
        pixels: &[u8],
        mask: &[u8],
        fish: &[[f32; 2]],
    ) -> Option<Command> {
        // Adjacent inference frames can show almost identical terrain
        // even during real movement. Compare over a movement window.
        let baseline = self.walking_since;
        let sample = baseline.is_none_or(|t| !self.continuous || now.saturating_sub(t) >= 900);
        let stalled = sample && self.terrain.stalled(pixels, baseline.is_some());
        let shore = petit_hud::shore::measure(mask).map(|s| Shore {
            normal: s.normal,
            distance: s.distance,
            pier_offset: s.pier_offset,
        });
        let target = self
            .task
            .select_target(petit_hud::targets::reachable(mask, fish));
        let gear = if !ready {
            Gear::Unavailable
        } else if petit_hud::fishing::exhausted(pixels) {
            Gear::Exhausted
        } else {
            Gear::Ready
        };
        let command = self.task.scan(
            now,
            Scan {
                gear,
                shore,
                target,
                stalled,
            },
        )?;
        self.walking_since = match command {
            Command::Walk(..) if sample => Some(now),
            Command::Walk(..) => baseline,
            _ => None,
        };
        Some(command)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    Delay(u32),
    Swipe(Gesture),
    Move {
        from: [i32; 2],
        to: [i32; 2],
        lease_ms: i32,
    },
    Aim(u32),
    Adjust(u32),
    Release,
    Hold,
    Rest,
    Stop,
}

pub fn input(command: Command) -> Input {
    match command {
        Command::Settle => Input::Delay(360),
        Command::Walk(dir, short) => Input::Swipe(navigation::walk(dir, short)),
        Command::Turn(angle) => Input::Swipe(navigation::turn(angle)),
        Command::Face(target) => Input::Swipe(navigation::face(target)),
        Command::Aim => Input::Aim(1150),
        Command::Adjust => Input::Adjust(470),
        Command::Eat => Input::Swipe(navigation::eat()),
        Command::Retract => {
            let rod = petit_hud::aim::ROD_BUTTON;
            Input::Swipe(Gesture {
                from: rod,
                to: rod,
                duration: 60,
                hold: 0,
                settle: 600,
            })
        }
        Command::Release => Input::Release,
        Command::Wait => Input::Delay(15),
        Command::Hold => Input::Hold,
        Command::Rest => Input::Rest,
        Command::Stop => Input::Stop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_task::coastal_run::Mode;

    #[test]
    fn movement_samples_span_time_and_first_sighting_brakes_before_aim() {
        let mut session = Session::continuous(Run::new(Mode::Patrol, 0));
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 84].fill(1);
        let mut scan = |now, fish: &[[f32; 2]]| {
            let command = session.scan(now, true, &pixels, &mask, fish).unwrap();
            session.input(command)
        };
        for t in [0, 140, 280, 420, 560, 700, 840] {
            assert!(matches!(scan(t, &[]), Input::Move { .. }));
        }
        // Unchanged terrain over a full window triggers a bounded recovery.
        assert!(matches!(scan(980, &[]), Input::Swipe(_)));
        let fish = [[640., 240.]];
        assert!(matches!(scan(2100, fish.as_slice()), Input::Delay(_)));
        assert!(matches!(scan(2600, fish.as_slice()), Input::Swipe(_)));
    }
}
