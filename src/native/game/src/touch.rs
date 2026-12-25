//! Game-specific coordinates and timing for the touch layout.
use petit_hud::navigation::{self, Gesture, Terrain};
use petit_task::{
    coastal_run::{Command, Gear, Run, Scan},
    patrol::Shore,
};

pub struct Session {
    pub task: Run,
    terrain: Terrain,
    walked: bool,
}

impl Session {
    pub fn new(task: Run) -> Self {
        Self {
            task,
            terrain: Terrain::default(),
            walked: false,
        }
    }

    pub fn scan(
        &mut self,
        now: u64,
        ready: bool,
        pixels: &[u8],
        mask: &[u8],
        fish: &[[f32; 2]],
    ) -> Option<Command> {
        let stalled = self.terrain.stalled(pixels, self.walked);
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
        self.walked = matches!(command, Command::Walk(..));
        Some(command)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    Delay(u32),
    Swipe(Gesture),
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
