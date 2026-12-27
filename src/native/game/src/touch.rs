//! Game-specific coordinates and timing for the touch layout.
mod aim;
mod approach;
mod camera;
mod equipment;
mod probe;
mod profile;

pub use aim::AimFrame;
use approach::{Approach, Step};
pub use equipment::FrameAction;
use petit_hud::{Gesture, STICK, STICK_RADIUS, Terrain};
use petit_task::{CastObservation, Command, Gear, PierEdge, Request, Run, Scan, Shore};

pub struct Session {
    pub task: Run,
    terrain: Terrain,
    walk_start: Option<(u64, Option<f32>)>,
    stick: Option<[i32; 2]>,
    missing_stick: bool,
    equipment: equipment::Equipment,
    recovery: Option<(u64, [f32; 2])>,
    press: Option<u64>,
    aim: aim::Aim,
    bobber: Option<petit_hud::Bobber>,
    probes: probe::Probes,
    wheel_seen_at: Option<u64>,
    approach: Option<Approach>,
    lost_shadow: bool,
    retries: approach::Retries,
    camera: camera::Camera,
    profile: Option<profile::Search>,
    continuous: bool,
}

impl Session {
    pub fn new(task: Run) -> Self {
        Self {
            task,
            terrain: Terrain::default(),
            walk_start: None,
            stick: None,
            missing_stick: false,
            equipment: equipment::Equipment::default(),
            recovery: None,
            press: None,
            aim: aim::Aim::default(),
            bobber: None,
            probes: probe::Probes::default(),
            wheel_seen_at: None,
            approach: None,
            lost_shadow: false,
            retries: approach::Retries::default(),
            camera: camera::Camera::default(),
            profile: None,
            continuous: false,
        }
    }

    pub fn continuous(task: Run) -> Self {
        Self {
            continuous: true,
            ..Self::new(task.with_moving_camera())
        }
    }

    pub fn request(&self) -> Request {
        match self.task.request() {
            Request::Aim if self.approach.is_some() => Request::Scan,
            request => request,
        }
    }

    /// Optional diagnostics. Observations never change the hook decision.
    pub fn first_dip(&mut self, pixels: &[u8], elapsed: u64) -> petit_hud::Dip {
        self.bobber
            .as_mut()
            .map_or(petit_hud::Dip::Unlocated, |b| b.observe(pixels, elapsed))
    }

    /// Optional extra observation for offline evaluation only.
    pub fn shadow_probe(&mut self, elapsed: u64, hud: petit_hud::FishingObservation) -> u8 {
        let located = self.bobber().and_then(petit_hud::Bobber::rest).is_some();
        self.probes.next(elapsed, hud, located)
    }

    pub fn bobber(&self) -> Option<&petit_hud::Bobber> {
        self.bobber.as_ref()
    }

    pub fn input(&mut self, command: Command) -> Input {
        // Only a stationary approach starts a new contact. Let the game
        // register the thumb before moving it on the next fresh observation.
        if matches!(command, Command::Face(_)) && self.approach.is_some() {
            self.stick = Some(STICK);
            return Input::Move {
                from: STICK,
                to: STICK,
                lease_ms: 900,
                tracking: true,
            };
        }
        if self.continuous
            && let Command::Walk(dir, false) = command
        {
            // Valid until renewed. An independent host timer cancels a
            // stalled capture or inference, even if no more frames arrive.
            let g = petit_hud::walk(dir, false);
            let tracking = self.approach.is_some() || self.task.confirming_target();
            let to = match self.stick {
                Some(point) if !tracking && self.recovery.is_none() => steer(point, g),
                _ => g.to,
            };
            self.stick = Some(to);
            if let Some(point) = self.camera.point {
                return Input::Pan {
                    stick: to,
                    camera: point,
                    lease_ms: 900,
                };
            }
            return Input::Move {
                from: g.from,
                to,
                lease_ms: 900,
                tracking,
            };
        }
        self.stick = None;
        self.recovery = None;
        self.missing_stick = false;
        match command {
            // Start looking as the hold animation opens. Ignore frames
            // before the first reticle instead of spending aim corrections.
            Command::Settle if self.continuous && self.task.after_landing() => Input::Delay(75),
            Command::Turn(angle) if self.continuous => Input::Swipe(camera::sweep(angle)),
            Command::Aim if self.continuous => Input::Aim(180),
            Command::Adjust if self.continuous => Input::Adjust(60),
            _ => input(command),
        }
    }

    /// Glare can fill the hollow even while the rim stays visible. Keep
    /// the current touch unless a warning arrives. Never start a new press
    /// or refresh the last reliable wheel sighting from this cue.
    pub fn obscured_reel(&self, now: u64, held: bool, red: bool) -> Option<Command> {
        if self.continuous
            && self.task.request() == Request::Reel
            && self
                .wheel_seen_at
                .is_some_and(|t| now.saturating_sub(t) < 2_000)
        {
            return Some(during_occlusion(held, red));
        }
        None
    }

    pub fn frame(
        &mut self,
        now: u64,
        observation: CastObservation,
        held: bool,
        since_input: u64,
        reticle: bool,
    ) -> Option<Command> {
        if let Some(profile) = &mut self.profile {
            profile.pause(now);
        }
        if !held && self.task.preparing_cast(now) {
            let pause = if observation.ready {
                self.equipment.ready()
            } else {
                self.equipment.obscured(now)
            };
            if pause {
                return Some(Command::Settle);
            }
        }
        if self.continuous
            && self.task.request() == Request::Aim
            && held
            && !reticle
            && !observation.hit
            && self
                .press
                .is_some_and(|start| now.saturating_sub(start) < 1500)
        {
            return Some(Command::Wait);
        }
        // A completely missing crank gets a shorter grace period than
        // glare. Visible gear immediately enters normal end confirmation.
        if self.continuous && self.task.request() == Request::Reel {
            if observation.reel {
                self.wheel_seen_at = Some(now);
            } else if !observation.ready
                && !observation.line_out
                && self
                    .wheel_seen_at
                    .is_some_and(|t| now.saturating_sub(t) < 200)
            {
                return Some(during_occlusion(held, observation.red));
            }
        } else {
            self.wheel_seen_at = None;
        }
        let command = self.task.frame(now, observation, held, since_input)?;
        match command {
            Command::Aim => {
                self.press = Some(now);
                self.bobber = None;
                self.probes = probe::Probes::default();
                self.aim = aim::Aim::default();
            }
            Command::Adjust | Command::Release | Command::Stop => self.press = None,
            _ => {}
        }
        Some(command)
    }

    pub fn scan(
        &mut self,
        now: u64,
        ready: bool,
        pixels: &[u8],
        mask: &[u8],
        fish: &[[f32; 2]],
    ) -> Option<Command> {
        self.lost_shadow = false;
        let command = self.scan_frame(now, ready, pixels, mask, fish)?;
        self.record_scan(now, ready, !fish.is_empty(), command);
        if ready {
            self.sample_scan(now, pixels);
        }
        Some(command)
    }

    /// True for the scan that abandoned a confirmed approach with the
    /// coast and rod still visible but no remaining detections.
    pub fn lost_shadow(&self) -> bool {
        self.lost_shadow
    }

    fn scan_frame(
        &mut self,
        now: u64,
        ready: bool,
        pixels: &[u8],
        mask: &[u8],
        fish: &[[f32; 2]],
    ) -> Option<Command> {
        // Adjacent inference frames can show almost identical terrain
        // even during real movement. Compare over a movement window.
        let baseline = self.walk_start;
        let sample = baseline.is_none_or(|(t, _)| !self.continuous || now.saturating_sub(t) >= 900);
        let (coast, edge) = petit_hud::touch_boundaries(mask, pixels);
        // Smooth sand can have the same brightness even after a full step.
        // A large change in distance to open water over that same window
        // is independent evidence of motion. Never compare across a ramp.
        let distance = coast
            .as_ref()
            .filter(|_| edge.is_none())
            .map(|s| s.distance);
        let moved = baseline
            .and_then(|(_, d)| d)
            .zip(distance)
            .is_some_and(|(a, b)| (a - b).abs() >= 0.04);
        let stalled = sample && self.terrain.stalled(pixels, baseline.is_some()) && !moved;
        let pier = edge.map(|e| PierEdge {
            normal: e.normal,
            distance: e.distance,
        });
        let shore = coast.map(|s| Shore {
            normal: s.normal,
            distance: s.distance,
            pier_offset: s.pier_offset,
        });
        let gear = if ready && self.equipment.ready() {
            // Respect the task deadline even when the menu just closed.
            Gear::Obscured
        } else if ready {
            if petit_hud::exhausted(pixels) {
                Gear::Exhausted
            } else {
                Gear::Ready
            }
        } else if !self.task.after_landing() && self.equipment.obscured(now) {
            // Stop both pointers and discard a pending sighting. The landing
            // dialogue and its timeout remain exclusively owned by the task.
            Gear::Obscured
        } else {
            Gear::Unavailable
        };
        if self.approach.is_some() {
            self.camera.follow(now, None);
            let command = self.position(now, gear, shore.filter(|_| pier.is_none()), mask, fish)?;
            if !matches!(command, Command::Settle)
                || gear != Gear::Ready
                || pier.is_some()
                || shore.is_none()
            {
                return Some(command);
            }
            // Lost the shadow before pressing the rod. There is no cast
            // animation to settle. Feed this still-valid shore to the patrol
            // once so it can steer the same pointer and scan the next frame.
        }
        let mut skipped = false;
        let candidates = petit_hud::reachable_fish(mask, fish).filter(|&point| {
            let skip = self.retries.skip(now, point);
            skipped |= skip;
            !skip
        });
        let target = self.task.select_target(candidates);
        let command = self.task.scan_with_pier(
            now,
            Scan {
                gear,
                shore,
                target,
                stalled,
            },
            pier,
        )?;
        if let Some(stats) = &mut self.profile {
            if gear == Gear::Ready {
                stats.patrol_frame(now, fish, mask, target, command);
                if skipped {
                    stats.skipped_target();
                }
            }
            if sample && baseline.is_some() {
                stats.movement_check(stalled);
            }
        }
        if self
            .recovery
            .is_some_and(|(start, _)| now.saturating_sub(start) >= 450)
            || !matches!(command, Command::Walk(..))
            || self.task.confirming_target()
        {
            self.recovery = None;
        }
        let pan = self.continuous
            && self.recovery.is_none()
            && self.stick.is_some()
            && matches!(command, Command::Walk(..))
            && pier.is_none()
            && !stalled
            && !self.task.confirming_target();
        self.camera.follow(
            now,
            shore
                .filter(|s| {
                    pan && s.distance < 0.32 && (s.pier_offset.is_none() || s.normal[0].abs() > 0.6)
                })
                .map(|s| s.normal),
        );
        let command = match command {
            Command::Face(point) if self.continuous => {
                self.walk_start = None;
                self.approach = Some(Approach::new(now, point));
                if self.stick.is_none() {
                    // Start the facing interval on the first real deflection.
                    return Some(command);
                }
                return self.position(now, gear, shore.filter(|_| pier.is_none()), mask, fish);
            }
            Command::Settle
                if self.continuous && gear == Gear::Ready && self.task.confirming_target() =>
            {
                // Renew the current pointer for one full-resolution verification
                // instead of braking on a single low-resolution observation.
                if let Some([x, y]) = self.stick {
                    Command::Walk([(x - STICK[0]) as f32, (y - STICK[1]) as f32], false)
                } else {
                    Command::Wait
                }
            }
            // Steer out of a collision on the current pointer. Keep scanning
            // throughout the sidestep so a fish or a lost shore preempts it.
            Command::Walk(dir, true) if self.continuous && stalled && self.stick.is_some() => {
                if petit_hud::joystick_active(pixels) {
                    self.recovery = Some((now, dir));
                    Command::Walk(dir, false)
                } else {
                    // The game ignored the press. Re-arm on the next scan.
                    if let Some(stats) = &mut self.profile {
                        stats.rearm();
                    }
                    Command::Wait
                }
            }
            Command::Walk(dir, _) if self.continuous && !stalled => {
                Command::Walk(self.recovery.map_or(dir, |(_, side)| side), false)
            }
            other => other,
        };
        // A press during landing can be ignored for the entire drag.
        // Only re-arm a stick missing for two separate observation windows.
        // Keep the existing collision and lost-coast handling authoritative.
        if sample
            && self.stick.is_some()
            && baseline.is_some()
            && matches!(command, Command::Walk(_, false))
            && !self.task.confirming_target()
        {
            let missing = !petit_hud::joystick_active(pixels);
            if missing && self.missing_stick {
                if let Some(stats) = &mut self.profile {
                    stats.rearm();
                }
                self.walk_start = None;
                self.camera.follow(now, None);
                return Some(Command::Wait);
            }
            self.missing_stick = missing;
        }
        self.walk_start = match command {
            Command::Walk(..) if sample => Some((now, distance)),
            Command::Walk(..) => baseline,
            _ => None,
        };
        Some(command)
    }

    fn position(
        &mut self,
        now: u64,
        gear: Gear,
        shore: Option<Shore>,
        mask: &[u8],
        fish: &[[f32; 2]],
    ) -> Option<Command> {
        let step = match (gear, shore) {
            (Gear::Ready, Some(shore)) => {
                self.approach
                    .as_mut()?
                    .advance(now, shore, petit_hud::reachable_fish(mask, fish))
            }
            _ => Step::Lost,
        };
        if let Step::Walk(direction) = step {
            return Some(Command::Walk(direction, false));
        }
        let approach = self.approach.take()?;
        if let Some(stats) = &mut self.profile {
            if matches!(step, Step::Ready) {
                stats.positioned();
            } else {
                stats.lost(
                    gear,
                    shore.is_some(),
                    approach.facing(),
                    approach.last,
                    fish,
                    mask,
                );
            }
        }
        if matches!(step, Step::Ready) {
            self.retries = approach::Retries::default();
            // Release the stick before the fresh, stationary aim frame.
            return Some(Command::Wait);
        }
        if gear == Gear::Ready && shore.is_some() {
            self.lost_shadow = fish.is_empty();
            self.retries.lost(approach.start);
        }
        // Finish the pending face command with a negative observation.
        // The task owns resumption and interruption, even on target loss.
        self.task.frame(
            now,
            CastObservation {
                ready: gear != Gear::Unavailable,
                ..Default::default()
            },
            false,
            0,
        )
    }
}

/// A pier edge can jump forty degrees and back in a single frame.
/// Limit large ordinary steering changes, but honor a deliberate reversal.
/// Ignore jitter up to 2° and turn about 17° at a time.
fn steer(point: [i32; 2], gesture: Gesture) -> [i32; 2] {
    let [x, y] = point;
    let dx = gesture.to[0] - x;
    let dy = gesture.to[1] - y;
    let squared = dx * dx + dy * dy;
    const JITTER: i32 = STICK_RADIUS * 36 / 1000;
    const TURN: i32 = STICK_RADIUS * 295 / 1000;
    if squared <= JITTER * JITTER {
        return point;
    }
    if (TURN * TURN..2 * STICK_RADIUS * STICK_RADIUS).contains(&squared) {
        let scale = TURN as f32 / (squared as f32).sqrt();
        return petit_hud::walk(
            [
                (x - gesture.from[0]) as f32 + scale * dx as f32,
                (y - gesture.from[1]) as f32 + scale * dy as f32,
            ],
            false,
        )
        .to;
    }
    gesture.to
}

#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    Delay(u32),
    Swipe(Gesture),
    Move {
        from: [i32; 2],
        to: [i32; 2],
        lease_ms: i32,
        tracking: bool,
    },
    Pan {
        stick: [i32; 2],
        camera: [i32; 2],
        lease_ms: i32,
    },
    Aim(u32),
    Adjust(u32),
    Drag([i32; 2], u32),
    Release,
    Hold,
    Rest,
    Stop,
}

pub fn input(command: Command) -> Input {
    match command {
        Command::Settle => Input::Delay(360),
        Command::Walk(dir, short) => Input::Swipe(petit_hud::walk(dir, short)),
        Command::Turn(angle) => Input::Swipe(petit_hud::turn(angle)),
        Command::Face(target) => Input::Swipe(petit_hud::face(target)),
        Command::Aim => Input::Aim(1150),
        Command::Adjust => Input::Adjust(470),
        Command::Eat => Input::Swipe(petit_hud::eat()),
        Command::Retract => {
            let rod = petit_hud::ROD_BUTTON;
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

fn during_occlusion(held: bool, red: bool) -> Command {
    if held && red {
        Command::Rest
    } else {
        Command::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_task::Mode;

    #[test]
    fn animation_frames_cannot_use_up_the_aim_budget() {
        let mut s = Session::continuous(Run::new(Mode::Single, 0));
        let initial = CastObservation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        assert_eq!(s.frame(0, initial, false, 0, false), Some(Command::Aim));
        for t in (180..900).step_by(40) {
            assert_eq!(
                s.frame(t, CastObservation::default(), true, t, false),
                Some(Command::Wait)
            );
        }
        assert_eq!(
            s.frame(920, CastObservation::default(), true, 920, true),
            Some(Command::Adjust)
        );
        let hit = CastObservation {
            hit: true,
            ..Default::default()
        };
        assert_eq!(s.frame(1020, hit, true, 100, true), Some(Command::Release));
        assert_eq!(s.task.request(), Request::Bite);
    }

    #[test]
    fn white_line_stays_held_until_the_first_red_frame() {
        let mut s = Session::continuous(Run::new(Mode::Single, 0));
        let ready = CastObservation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        let hit = CastObservation {
            hit: true,
            ..Default::default()
        };
        let hook = CastObservation {
            bite: true,
            ..Default::default()
        };
        let wheel = |red| CastObservation {
            reel: true,
            red,
            ..Default::default()
        };
        assert_eq!(s.frame(30325, ready, false, 0, false), Some(Command::Aim));
        assert_eq!(s.frame(30939, hit, true, 614, true), Some(Command::Release));
        assert_eq!(
            s.frame(36313, hook, false, 5374, false),
            Some(Command::Hold)
        );
        // Actual white/yellow wheel observations from a recorded fight.
        // A held touch must not reset its age on a repeated Hold command.
        for elapsed in [288, 533, 1125, 1756, 2376, 2966] {
            assert_eq!(
                s.frame(36313 + elapsed, wheel(false), true, elapsed, false),
                Some(Command::Hold)
            );
        }
        assert_eq!(
            s.frame(39388, wheel(true), true, 3075, false),
            Some(Command::Rest)
        );
    }

    #[test]
    fn brief_loss_of_the_crank_in_surf_does_not_start_landing() {
        let mut s = Session::continuous(Run::new(Mode::Single, 0));
        let idle = CastObservation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        let lock = CastObservation {
            hit: true,
            ..Default::default()
        };
        let bite = CastObservation {
            bite: true,
            ..Default::default()
        };
        let reel = || CastObservation {
            reel: true,
            ..Default::default()
        };
        assert_eq!(s.frame(0, idle, false, 0, false), Some(Command::Aim));
        assert_eq!(s.frame(400, lock, true, 400, true), Some(Command::Release));
        assert_eq!(s.frame(3600, bite, false, 3200, false), Some(Command::Hold));
        assert_eq!(s.frame(3950, reel(), true, 350, false), Some(Command::Hold));
        assert_eq!(
            s.frame(4000, Default::default(), true, 400, false),
            Some(Command::Wait)
        );
        let red = CastObservation {
            red: true,
            ..Default::default()
        };
        assert_eq!(s.frame(4050, red, true, 450, false), Some(Command::Rest));
        assert_eq!(
            s.frame(4130, Default::default(), false, 80, false),
            Some(Command::Wait)
        );
        assert_eq!(
            s.frame(4200, reel(), false, 150, false),
            Some(Command::Hold)
        );
        assert_eq!(
            s.frame(4450, Default::default(), true, 250, false),
            Some(Command::Hold)
        );
        assert_eq!(
            s.frame(4560, Default::default(), true, 360, false),
            Some(Command::Release)
        );
        assert_eq!(s.request(), Request::Evidence);
    }

    #[test]
    fn a_receding_shore_shows_progress_on_featureless_sand() {
        let mut session = Session::continuous(Run::new(Mode::Patrol, 0));
        let pixels = vec![0; 1280 * 576 * 4];
        let mut step = |t, gap: usize| {
            let mut mask = vec![0; 320 * 192];
            mask[..320 * (114 - gap)].fill(1);
            session.scan(t, true, &pixels, &mask, &[]).unwrap()
        };
        for (t, gap) in [(0, 24), (400, 30), (920, 38), (1840, 46)] {
            let command = step(t, gap);
            assert!(
                matches!(command, Command::Walk(_, false)),
                "{t}: {command:?}"
            );
        }
        // Small waves must not hide a stationary avatar.
        assert!(matches!(step(2800, 44), Command::Walk(_, true)));
        assert_eq!(step(3700, 46), Command::Stop);
    }

    #[test]
    fn a_collision_steers_without_lifting_and_a_fish_preempts_the_sidestep() {
        let mut s = Session::continuous(Run::island());
        let mut pixels = vec![0; 1280 * 576 * 4];
        for y in 398..434 {
            pixels[(y * 1280 + 122) * 4..(y * 1280 + 158) * 4].fill(230);
        }
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 81].fill(1);
        let mut step = |now, fish: &[[f32; 2]]| {
            let cmd = s.scan(now, true, &pixels, &mask, fish).unwrap();
            s.input(cmd)
        };
        let start = step(0, &[]);
        let side = step(930, &[]);
        assert!(matches!(side, Input::Move { .. }));
        assert_ne!(start, side);
        assert_eq!(step(1150, &[]), side);
        assert!(matches!(
            step(1200, &[[490., 210.]]),
            Input::Move { tracking: true, .. }
        ));
    }

    #[test]
    fn a_chat_bubble_stops_the_walk_and_invalidates_the_pending_fish() {
        let mut s = Session::continuous(Run::island());
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 84].fill(1);
        let mut scan = |now, ready, fish: &[[f32; 2]]| {
            let cmd = s.scan(now, ready, &pixels, &mask, fish).unwrap();
            s.input(cmd)
        };
        let fish = [[663., 240.]];
        assert!(matches!(scan(0, true, &[]), Input::Move { .. }));
        assert!(matches!(
            scan(60, true, &fish),
            Input::Move { tracking: true, .. }
        ));
        assert!(matches!(scan(120, false, &fish), Input::Delay(_)));
        assert!(matches!(scan(810, false, &fish), Input::Delay(_)));
        assert!(matches!(scan(920, true, &fish), Input::Delay(_)));
        assert!(matches!(scan(1000, true, &[]), Input::Delay(_)));
        assert!(matches!(scan(1050, true, &[]), Input::Move { .. }));
        assert!(matches!(scan(1100, false, &[]), Input::Delay(_)));
        assert!(matches!(scan(3480, false, &[]), Input::Delay(_)));
        assert!(matches!(scan(4100, false, &[]), Input::Delay(_)));
        assert_eq!(scan(7100, false, &[]), Input::Stop);
    }

    #[test]
    fn keep_a_visible_thumb_across_long_walks_and_rearm_an_ignored_drag() {
        let mut s = Session::continuous(Run::island());
        let mut pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 81].fill(1);
        let mut tick = |i: u64, visible| {
            // Water can change even when an ignored touch leaves the avatar in place.
            pixels.fill((i % 2 * 50) as u8);
            if visible {
                for y in 398..434 {
                    pixels[(y * 1280 + 122) * 4..(y * 1280 + 158) * 4].fill(230);
                }
            }
            let cmd = s.scan(i * 910, true, &pixels, &mask, &[]).unwrap();
            s.input(cmd)
        };
        for i in 0..14 {
            assert!(matches!(tick(i, i != 6), Input::Move { .. }));
        }
        assert!(matches!(tick(14, false), Input::Move { .. }));
        assert!(matches!(tick(15, false), Input::Delay(_)));
        assert!(matches!(tick(16, false), Input::Move { .. }));
    }

    #[test]
    fn ignore_a_one_frame_pier_spike_but_follow_a_sustained_bend() {
        let start = petit_hud::walk([-148., 170.], false).to;
        let turn = petit_hud::walk([-2., 224.], false);
        let partial = steer(start, turn);
        assert!(partial[0] > start[0] && partial[0] < start[0] + 46);
        let back = petit_hud::walk([-132., 182.], false);
        assert_eq!(steer(partial, back), back.to);
        assert_eq!(steer(steer(partial, turn), turn), turn.to);
    }

    #[test]
    fn suppress_stick_jitter_until_the_direction_drifts_or_walking_stops() {
        let mut s = Session::continuous(Run::new(Mode::Patrol, 0));
        let walk = |offset| Command::Walk([-225., offset], false);
        let start = s.input(walk(0.));
        assert_eq!(s.input(walk(4.)), start);
        assert_eq!(s.input(walk(7.)), start);
        let turn = s.input(walk(11.));
        assert_ne!(turn, start);
        assert_eq!(s.input(walk(7.)), turn);
        s.input(Command::Settle);
        assert_ne!(s.input(walk(7.)), turn);
    }

    #[test]
    fn turn_on_a_bend_without_releasing_the_walk_and_drop_the_pan_for_a_fish() {
        let mut s = Session::continuous(Run::island());
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        for (row, line) in mask.as_chunks_mut::<320>().0.iter_mut().enumerate() {
            for (col, label) in line.iter_mut().enumerate() {
                *label = u8::from(row * 2 + col < 320);
            }
        }
        let mut step = |now, fish: &[[f32; 2]]| {
            let cmd = s.scan(now, true, &pixels, &mask, fish).unwrap();
            s.input(cmd)
        };
        assert!(matches!(step(0, &[]), Input::Move { .. }));
        assert!(matches!(
            step(40, &[]),
            Input::Pan {
                camera: [1340, 480],
                ..
            }
        ));
        assert!(matches!(step(100,&[]), Input::Pan{camera:[x,480],..} if x<1340));
        assert!(matches!(
            step(150, &[[420., 200.]]),
            Input::Move { tracking: true, .. }
        ));
    }

    #[test]
    fn island_follows_the_ramp_only_with_a_ready_rod_and_a_fresh_edge() {
        let mut s = Session::continuous(Run::island());
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        for row in &mut mask.as_chunks_mut::<320>().0[..116] {
            row[45..136].fill(2);
        }
        let scan = |s: &mut Session, now, ready, mask: &[u8]| {
            s.scan(now, ready, &pixels, mask, &[]).unwrap()
        };
        assert!(matches!(scan(&mut s,0,true,&mask),Command::Walk([x,y],false) if x<0. && y>0.));
        assert_eq!(scan(&mut s, 60, true, &[]), Command::Settle);
        assert_eq!(scan(&mut s, 400, false, &mask), Command::Settle);
        assert_eq!(scan(&mut s, 6400, false, &mask), Command::Stop);
    }

    #[test]
    fn stationary_contact_gets_a_full_turn_before_pressing_the_rod() {
        let mut s = Session::continuous(Run::island());
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 84].fill(1);
        let scan = |s: &mut Session, now| {
            let cmd = s.scan(now, true, &pixels, &mask, &[[663., 240.]]).unwrap();
            s.input(cmd)
        };
        assert!(matches!(scan(&mut s, 0), Input::Delay(_)));
        assert!(
            matches!(scan(&mut s, 60), Input::Move { from, to, tracking:true, .. } if from==to)
        );
        for now in [106, 175, 233] {
            assert!(matches!(scan(&mut s, now), Input::Move { from, to, .. } if to[1]<from[1]));
        }
        assert!(matches!(scan(&mut s, 286), Input::Delay(_)));
        assert_eq!(s.request(), Request::Aim);
    }

    #[test]
    fn verify_in_motion_until_a_close_cast_or_target_loss() {
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 84].fill(1);
        let mut s = Session::continuous(Run::island());
        let scan = |s: &mut Session, now, fish: &[[f32; 2]]| {
            assert_eq!(s.request(), Request::Scan);
            let cmd = s.scan(now, true, &pixels, &mask, fish).unwrap();
            s.input(cmd)
        };
        assert!(matches!(
            scan(&mut s, 0, &[]),
            Input::Move {
                tracking: false,
                ..
            }
        ));
        for (t, x) in [(40, 355.), (80, 370.), (120, 382.)] {
            assert!(matches!(
                scan(&mut s, t, &[[x, 190.]]),
                Input::Move { tracking: true, .. }
            ));
        }
        // The fish disappeared but the beach is still visible. Steering
        // must continue on the current touch, without a 360 ms blind spot.
        assert!(matches!(
            scan(&mut s, 250, &[]),
            Input::Move {
                tracking: false,
                ..
            }
        ));
        assert_eq!(s.request(), Request::Scan);
        assert_eq!(s.task.report().attempts, 0);
        assert!(matches!(
            scan(&mut s, 287, &[[402., 190.]]),
            Input::Move { tracking: true, .. }
        ));
        assert_eq!(s.task.report().attempts, 0);
    }

    #[test]
    fn a_missing_shore_still_releases_the_thumb_during_approach() {
        let mut s = Session::continuous(Run::island());
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 84].fill(1);
        for (at, fish) in [
            (0, &[][..]),
            (40, &[[355., 190.]][..]),
            (80, &[[370., 190.]][..]),
        ] {
            let command = s.scan(at, true, &pixels, &mask, fish).unwrap();
            assert!(matches!(s.input(command), Input::Move { .. }));
        }
        mask.fill(0);
        let command = s.scan(120, true, &pixels, &mask, &[]).unwrap();
        assert!(matches!(s.input(command), Input::Delay(_)));
        assert_eq!(s.request(), Request::Scan);
        assert_eq!(s.task.report().attempts, 0);
    }

    #[test]
    fn a_stalled_walk_without_a_thumb_rearms_before_approaching_a_fish() {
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
        // Stop the ignored pointer. No blocking swipe precedes the next scan.
        assert_eq!(scan(980, &[]), Input::Delay(15));
        assert!(matches!(scan(1010, &[]), Input::Move { .. }));
        let fish = [[640., 240.]];
        assert!(matches!(
            scan(1090, fish.as_slice()),
            Input::Move { tracking: true, .. }
        ));
        assert!(matches!(
            scan(1160, fish.as_slice()),
            Input::Move { tracking: true, .. }
        ));
        assert!(matches!(scan(1360, fish.as_slice()), Input::Delay(_)));
        assert_eq!(session.request(), Request::Aim);
    }
}
