//! Feedback from a rod drag usually reaches the display one observation late.
//! Use delivery times, not loop counts: changing detector speed changes the lag.
mod facing;

use self::facing::Facing;
use super::{Input, Session};
use petit_hud::{Center, Heading, ROD_BUTTON, aim_offset, drag_offset};
use petit_task::{CastObservation, Command, Request};

#[derive(Clone, Copy, Debug, Default)]
pub struct AimFrame<'a> {
    pub hit: bool,
    pub ring: Option<Center>,
    pub fish: &'a [Center],
    pub heading: Option<Heading>,
}

struct Drag {
    at: u64,
    error: Center,
    response: Center,
}

impl Drag {
    const SETTLED_MS: u64 = 155;

    fn visible(&self, since: u64, error: Option<Center>) -> bool {
        // A clipped drag, lost fish or stalled render must never deadlock the rod.
        if since >= Self::SETTLED_MS {
            return true;
        }
        let [dx, dy] = self.response;
        let size = dx * dx + dy * dy;
        if since < 50 || size < 100. {
            return since >= 105;
        }
        let Some([x, y]) = error else { return false };
        let progress = (self.error[0] - x) * dx + (self.error[1] - y) * dy;
        progress >= size * 0.6
    }
}

// A solid ring can still be behind the head or just touch the near
// edge of a shadow. Spend at most one extra movement on either case.
struct Correction {
    at: u64,
    error: Center,
    trailing: bool,
}

fn heading_x(heading: Heading) -> f64 {
    match heading {
        Heading::Left => -1.,
        Heading::Right => 1.,
    }
}

/// The rear, shoreward corner can graze a shadow even though neither
/// component alone warrants an extra drag. Positive x means fish to the right.
fn low_tail([x, y]: Center, direction: f64) -> bool {
    direction * x >= 10. && y <= -16.
}

impl Correction {
    fn for_hit(at: u64, error: Center, direction: f64) -> Option<Self> {
        let [x, y] = error;
        let trailing = direction * x >= 16. || low_tail(error, direction);
        // During the opening zoom the shadow moves down. Do not chase
        // a fish already below the ring or steer against a known heading.
        let near_edge =
            direction == 0. && (y <= -40. || (y <= -16. && x.abs() >= 16. && x.hypot(y) >= 32.));
        (trailing || near_edge).then_some(Self {
            at,
            error,
            trailing,
        })
    }
}

pub(super) struct Aim {
    point: [i32; 2],
    opening: Option<(u64, f64)>,
    last_shadow: Option<(u64, Center)>,
    velocity: Center,
    pending: Option<Drag>,
    facing: Option<Facing>,
    correction: Option<Correction>,
}

impl Default for Aim {
    fn default() -> Self {
        Self {
            point: ROD_BUTTON,
            opening: None,
            last_shadow: None,
            velocity: [0.; 2],
            pending: None,
            facing: None,
            correction: None,
        }
    }
}

impl Aim {
    /// During the opening zoom a fish can leave the viewport before
    /// a ring appears. Never infer a miss from a blank frame alone.
    fn lost_before_drag(&mut self, at: u64, frame: &AimFrame<'_>) -> bool {
        if frame.hit || self.point != ROD_BUTTON || self.pending.is_some() {
            self.last_shadow = None;
            return false;
        }
        match frame.fish {
            [] => (),
            &[fish] => self.last_shadow = Some((at, fish)),
            _ => self.last_shadow = None,
        }
        let (Some((seen, [x, y])), Some([rx, ry])) = (self.last_shadow, frame.ring) else {
            return false;
        };
        at.saturating_sub(seen) >= 500 && (x - rx).hypot(y - ry) >= 180.
    }

    fn observe(
        &mut self,
        at: u64,
        since: u64,
        fish: &[Center],
        error: Option<Center>,
        hit: bool,
    ) -> bool {
        if let Some(pending) = &self.pending {
            // The ring can turn solid before camera follow has finished.
            // Release on this frame only if the remaining drag and swim
            // still leave the shadow inside the central hit window.
            let aligned = hit
                && since >= 75
                && error.is_some()
                && pending.error.iter().enumerate().all(|(i, &offset)| {
                    let horizon = (at.saturating_sub(pending.at).min(300) + 100) as f64;
                    (offset - pending.response[i] + self.velocity[i] * horizon).abs()
                        <= [30., 55.][i]
                });
            if !aligned && !pending.visible(since, error) {
                return false;
            }
            // Estimate swimming from the change in relative position *after*
            // subtracting camera and reticle motion caused by this drag.
            let elapsed = at.saturating_sub(pending.at);
            if let Some(error) = error.filter(|_| (60..=450).contains(&elapsed)) {
                for (i, v) in self.velocity.iter_mut().enumerate() {
                    let delta = error[i] - pending.error[i] + pending.response[i];
                    let speed = delta / elapsed as f64;
                    *v = if speed.abs() <= 0.28 {
                        0.6 * *v + 0.4 * speed
                    } else {
                        0.
                    };
                }
            } else {
                self.velocity = [0.; 2];
            }
            self.pending = None;
        } else if self.point == ROD_BUTTON {
            // The opening zoom moves everything downwards. Only lateral
            // travel of an unambiguous shadow is useful before the first drag.
            if let &[[x, _]] = fish {
                if let Some((t, old)) = self.opening {
                    let elapsed = at.saturating_sub(t);
                    // Keep the baseline across sub-40 ms frames, otherwise
                    // a steady 30 Hz stream never yields a velocity sample.
                    if elapsed < 40 && (x - old).abs() <= 10. {
                        return true;
                    }
                    if !(40..=300).contains(&elapsed) {
                        self.velocity[0] = 0.;
                    } else {
                        let speed = (x - old) / elapsed as f64;
                        self.velocity[0] = if speed.abs() <= 0.25 {
                            0.3 * self.velocity[0] + 0.7 * speed
                        } else {
                            0.
                        };
                    }
                }
                self.opening = Some((at, x));
            } else {
                self.opening = None;
                self.velocity = [0.; 2];
            }
        }
        true
    }

    fn adjust(&mut self, at: u64, age: u64, error: Center) -> Input {
        let direction = self.facing.as_ref().map_or(0., |f| f.drag_direction(at));
        let lead = (age.min(120) + 150) as f64;
        // Camera follow can briefly reverse apparent velocity. With two
        // clear views of the head, put the bait a little ahead of it.
        let mut lateral = (self.velocity[0] * lead).clamp(-32., 32.);
        if direction != 0. {
            let mut advance = (lateral * direction).max(18.);
            if self.point == ROD_BUTTON
                && let Some(facing) = &self.facing
            {
                advance = advance.max(facing.opening_lead(age));
            }
            lateral = direction * advance;
        }
        let target = [
            error[0] + lateral,
            error[1] + (self.velocity[1] * lead).clamp(-16., 16.),
        ];
        let point = drag_offset(self.point, target);
        if self.point == point {
            return Input::Delay(60);
        }
        // Physical pointer pixels -> model pixels including camera follow.
        let response = [
            f64::from(point[0] - self.point[0]) * 1.49,
            f64::from(point[1] - self.point[1]) * 1.02,
        ];
        self.pending = Some(Drag {
            at,
            error,
            response,
        });
        self.point = point;
        Input::Drag(point, 48)
    }
}

impl Session {
    /// Update the held rod from one timestamped game frame. A frame that
    /// predates the last correction must neither release nor spend a retry.
    pub fn aim(&mut self, now: u64, since: u64, age: u64, frame: AimFrame<'_>) -> Option<Input> {
        if !self.continuous || self.request() != Request::Aim {
            return None;
        }
        let at = now.saturating_sub(age);
        let stray = self.aim.lost_before_drag(at, &frame);
        self.aim.facing = Facing::observe(self.aim.facing.take(), at, &frame);
        let direction = self.aim.facing.as_ref().map_or(0., Facing::direction);
        let AimFrame {
            hit, ring, fish, ..
        } = frame;
        let error = ring.and_then(|r| aim_offset(r, fish));
        let correct = if hit && self.aim.correction.is_none() && fish.len() == 1 {
            // A single heading can only defer an early release while the
            // previous drag is still settling. Steering needs two votes.
            if direction == 0.
                && self.aim.pending.is_some()
                && since.saturating_sub(age) < Drag::SETTLED_MS
                && let (Some(heading), Some(offset)) = (frame.heading, error)
                && low_tail(offset, heading_x(heading))
            {
                return Some(Input::Delay(0));
            }
            error.and_then(|e| Correction::for_hit(now, e, direction))
        } else {
            None
        };
        let release = hit && correct.is_none();
        // Early acceptance of a projected hit can release the rod, but
        // never use that partial motion to compute a second correction.
        if !self
            .aim
            .observe(at, since.saturating_sub(age), fish, error, release)
        {
            return Some(Input::Delay(0));
        }
        let obs = CastObservation {
            hit: release,
            fish: !fish.is_empty(),
            ..Default::default()
        };
        let command = self.frame(now, obs, true, since, ring.is_some())?;
        if command == Command::Release {
            if stray {
                self.task.missed_release(now);
            }
            self.bobber = ring.and_then(petit_hud::Bobber::new);
            if let (Some(profile), Some(correction)) = (&mut self.profile, &self.aim.correction) {
                profile.correction(
                    correction.trailing,
                    now.saturating_sub(correction.at),
                    correction.error,
                    error.filter(|_| fish.len() == 1),
                );
            }
        }
        match (command, error) {
            (Command::Adjust, Some(error)) => {
                if let Some(correction) = correct {
                    self.aim.correction = Some(correction);
                }
                Some(self.aim.adjust(at, age, error))
            }
            (Command::Adjust, None) => Some(Input::Delay(60)),
            _ => Some(self.input(command)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_task::{Mode, Run};

    fn scene(hit: bool, ring: Option<Center>, fish: &[Center]) -> AimFrame<'_> {
        AimFrame {
            hit,
            ring,
            fish,
            heading: None,
        }
    }

    fn held() -> Session {
        let mut s = Session::continuous(Run::new(Mode::Single, 0));
        let obs = CastObservation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        assert_eq!(s.frame(0, obs, false, 0, false), Some(Command::Aim));
        s
    }

    #[test]
    fn a_fish_leaving_the_zoom_before_the_first_drag_does_not_cost_a_full_bite_window() {
        let mut s = Session::continuous(Run::island());
        for now in [0, 1] {
            s.task
                .scan(
                    now,
                    petit_task::Scan {
                        gear: petit_task::Gear::Ready,
                        shore: Some(petit_task::Shore {
                            normal: [0., -1.],
                            distance: 0.15,
                            pier_offset: None,
                        }),
                        target: Some([0.5, 0.3]),
                        stalled: false,
                    },
                )
                .unwrap();
        }
        let obs = CastObservation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        assert_eq!(s.frame(2, obs, false, 0, false), Some(Command::Aim));
        // The shadow ran up and right while the first reticle opened
        // on the opposite shore. No correction ever reached the game.
        let leaving = scene(false, None, &[[792.5, 69.5]]);
        assert_eq!(s.aim(521, 475, 62, leaving), Some(Input::Delay(15)));
        let blank = scene(false, Some([440., 461.]), &[]);
        for t in (620..1520).step_by(100) {
            assert_eq!(s.aim(t, t - 46, 40, blank), Some(Input::Delay(60)));
        }
        assert_eq!(s.aim(1520, 1474, 56, blank), Some(Input::Release));
        let line = || CastObservation {
            line_out: true,
            ..Default::default()
        };
        assert_eq!(
            s.frame(5520, line(), false, 4000, false),
            Some(Command::Wait)
        );
        assert_eq!(
            s.frame(5740, line(), false, 4220, false),
            Some(Command::Retract)
        );
    }

    #[test]
    fn a_temporary_occlusion_or_solid_ring_cannot_mark_a_miss() {
        let mut aim = Aim::default();
        let visible = scene(false, None, &[[792., 69.]]);
        let far = scene(false, Some([440., 461.]), &[]);
        let near = scene(false, Some([747., 118.]), &[]);
        assert!(!aim.lost_before_drag(200, &visible));
        assert!(!aim.lost_before_drag(650, &far));
        assert!(!aim.lost_before_drag(890, &near));
        assert!(!aim.lost_before_drag(932, &AimFrame { hit: true, ..far }));
        assert!(!aim.lost_before_drag(1010, &far));
        assert!(!aim.lost_before_drag(1275, &visible));
        aim.adjust(1275, 40, [40., 50.]);
        assert!(!aim.lost_before_drag(1810, &far));
    }

    #[test]
    fn fast_frames_accumulate_motion_before_the_first_drag() {
        // First cast at Glenn's beach. Preserve displacement when an
        // extra observation arrives between the two usable samples.
        let mut aim = Aim::default();
        for (at, x) in [(1688, 618.5), (1716, 620.), (1740, 622.)] {
            aim.observe(at, 0, &[[x, 220.]], None, false);
        }
        aim.adjust(1740, 30, [50., 0.]);
        assert!(aim.point[0] > drag_offset(ROD_BUTTON, [50., 0.])[0]);
    }

    #[test]
    fn do_not_lead_after_a_gap_or_a_target_switch() {
        for (at, x) in [(300, 710.), (650, 624.)] {
            let mut aim = Aim::default();
            for (t, cx) in [(200, 615.), (270, 620.), (at, x)] {
                aim.observe(t, 0, &[[cx, 220.]], None, false);
            }
            aim.adjust(at, 30, [50., 0.]);
            assert_eq!(aim.point, drag_offset(ROD_BUTTON, [50., 0.]));
        }
    }

    #[test]
    fn follow_a_leftward_shadow_without_doubling_the_first_drag() {
        // Empty cast at 53.6 s. The second frame still showed the old ring.
        let mut s = held();
        for (t, x) in [(292, 566.), (375, 555.)] {
            s.aim(t, t, 70, scene(false, None, &[[x, 200.]])).unwrap();
        }
        let drag = s.aim(
            462,
            462,
            70,
            scene(false, Some([652., 237.]), &[[542., 236.]]),
        );
        assert!(matches!(drag, Some(Input::Drag([2025..=2060, _], _))));
        assert_eq!(
            s.aim(
                599,
                137,
                70,
                scene(false, Some([650., 259.]), &[[528., 260.]])
            ),
            Some(Input::Delay(0))
        );
        assert_eq!(
            s.aim(
                689,
                227,
                70,
                scene(true, Some([564., 270.]), &[[559., 268.]])
            ),
            Some(Input::Release)
        );
    }

    #[test]
    fn a_crossing_during_a_pending_drag_does_not_release_a_stale_hit() {
        let mut s = held();
        let first = s.aim(
            463,
            463,
            70,
            scene(false, Some([750., 247.]), &[[693., 204.]]),
        );
        assert!(matches!(first, Some(Input::Drag(..))));
        assert_eq!(
            s.aim(
                606,
                143,
                70,
                scene(false, Some([731., 276.]), &[[668., 218.]])
            ),
            Some(Input::Delay(0))
        );
        // A transient hit can also be seen before the command reaches the game.
        assert_eq!(
            s.aim(
                615,
                152,
                124,
                scene(true, Some([731., 276.]), &[[731., 276.]])
            ),
            Some(Input::Delay(0))
        );
        assert_eq!(
            s.aim(
                743,
                280,
                70,
                scene(true, Some([684., 266.]), &[[673., 228.]])
            ),
            Some(Input::Release)
        );
    }

    #[test]
    fn release_an_incoming_solid_hit_without_waiting_for_camera_follow() {
        let mut s = held();
        let first = s.aim(
            432,
            432,
            70,
            scene(false, Some([550., 240.]), &[[620., 291.]]),
        );
        assert!(matches!(first, Some(Input::Drag(..))));
        assert_eq!(
            s.aim(
                624,
                182,
                67,
                scene(true, Some([592., 260.]), &[[620., 292.]])
            ),
            Some(Input::Release)
        );
    }

    #[test]
    fn right_facing_fish_during_leftward_camera_motion() {
        let mut s = held();
        for (t, x) in [(221, 704.), (286, 695.5)] {
            let fish = [[x, 204.]];
            s.aim(
                t,
                t,
                40,
                AimFrame {
                    fish: &fish,
                    heading: Some(Heading::Right),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let frame = AimFrame {
            fish: &[[688., 223.]],
            heading: Some(Heading::Right),
            ring: Some([748., 245.]),
            hit: false,
        };
        // Raw velocity aimed left of the fish at 2087.
        assert_eq!(
            s.aim(346, 346, 41, frame),
            Some(Input::Drag([2110, 777], 48))
        );
    }

    #[test]
    fn keep_a_confirmed_left_turn_over_an_ambiguous_first_drag() {
        let mut s = held();
        for (now, age, fish) in [
            (237, 42, [576.5, 241.5]),
            (286, 46, [579.5, 250.5]),
            (346, 39, [588.5, 269.]),
        ] {
            let frame = AimFrame {
                heading: Some(Heading::Left),
                fish: &[fish],
                ..Default::default()
            };
            s.aim(now, now, age, frame).unwrap();
        }
        // Against a left-facing fish the opening zoom suggested 26 px
        // to the right. Stay 18 px to its left instead.
        let frame = scene(false, Some([544., 250.]), &[[596., 282.]]);
        assert_eq!(
            s.aim(407, 386, 46, frame),
            Some(Input::Drag([2155, 810], 48))
        );
    }

    fn first_hit_at_pier() -> (Session, AimFrame<'static>) {
        // The opening zoom obscured the heading until the apparent hit.
        let mut session = held();
        let first = scene(false, Some([571., 238.]), &[[624., 231.]]);
        assert!(matches!(
            session.aim(369, 369, 56, first),
            Some(Input::Drag(..))
        ));
        let trailing = AimFrame {
            hit: true,
            heading: Some(Heading::Right),
            fish: &[[642., 244.]],
            ring: Some([627., 264.]),
        };
        assert_eq!(session.aim(524, 151, 50, trailing), Some(Input::Delay(0)));
        (session, trailing)
    }

    #[test]
    fn check_the_low_trailing_corner_before_an_early_release() {
        let (mut session, trailing) = first_hit_at_pier();
        assert!(matches!(
            session.aim(583, 210, 38, trailing),
            Some(Input::Drag(..))
        ));
        assert_eq!(session.aim(820, 230, 42, trailing), Some(Input::Release));

        let mut session = held();
        let first = AimFrame {
            heading: Some(Heading::Right),
            fish: &[[655., 210.5]],
            ..Default::default()
        };
        session.aim(277, 277, 43, first).unwrap();
        let miss = AimFrame {
            fish: &[[656., 216.]],
            ring: Some([640., 242.]),
            ..first
        };
        assert!(matches!(
            session.aim(328, 328, 39, miss),
            Some(Input::Drag(..))
        ));
        let second = AimFrame {
            fish: &[[669.5, 229.5]],
            ring: Some([657., 254.]),
            ..trailing
        };
        // The first drag hasn't yet been observed. Don't double it.
        assert_eq!(session.aim(500, 164, 39, second), Some(Input::Delay(0)));
        assert!(matches!(
            session.aim(553, 217, 38, second),
            Some(Input::Drag(..))
        ));
    }

    #[test]
    fn a_single_heading_cannot_trigger_a_second_drag() {
        for heading in [None, Some(Heading::Left)] {
            let (mut session, trailing) = first_hit_at_pier();
            assert_eq!(
                session.aim(
                    583,
                    210,
                    38,
                    AimFrame {
                        heading,
                        ..trailing
                    }
                ),
                Some(Input::Release)
            );
        }
        for (fish, ring) in [([650., 240.], [636., 239.]), ([655., 238.], [668., 259.])] {
            let mut session = held();
            let frame = AimFrame {
                fish: std::slice::from_ref(&fish),
                heading: Some(Heading::Right),
                ..Default::default()
            };
            session.aim(255, 255, 40, frame).unwrap();
            let hit = AimFrame {
                hit: true,
                ring: Some(ring),
                ..frame
            };
            assert_eq!(session.aim(330, 330, 34, hit), Some(Input::Release));
        }
    }

    #[test]
    fn a_solid_ring_trailing_the_tail_only_extends_aim_once() {
        let mut s = held();
        let first = AimFrame {
            fish: &[[587.5, 289.]],
            heading: Some(Heading::Left),
            ring: Some([625., 288.]),
            hit: false,
        };
        assert!(matches!(s.aim(535, 535, 42, first), Some(Input::Drag(..))));
        let pending = AimFrame {
            fish: &[[593.5, 295.]],
            ring: Some([641., 293.]),
            ..first
        };
        assert_eq!(s.aim(675, 83, 35, pending), Some(Input::Delay(0)));
        let hit = AimFrame {
            fish: &[[588.5, 300.]],
            ring: Some([619., 296.]),
            hit: true,
            ..first
        };
        assert_eq!(s.aim(716, 152, 29, hit), Some(Input::Delay(0)));
        assert!(matches!(
            s.aim(754, 190, 32, hit),
            Some(Input::Drag([2070..=2090, _], _))
        ));
        assert_eq!(s.aim(916, 158, 35, hit), Some(Input::Release));
    }

    #[test]
    fn a_partial_hit_does_not_issue_the_same_rightward_drag_twice() {
        let mut s = held();
        let seen = AimFrame {
            fish: &[[670., 293.]],
            heading: Some(Heading::Right),
            ..Default::default()
        };
        s.aim(377, 377, 37, seen).unwrap();
        let first = AimFrame {
            fish: &[[675., 299.5]],
            ring: Some([638., 249.]),
            ..seen
        };
        assert_eq!(
            s.aim(445, 398, 33, first),
            Some(Input::Drag([2167, 821], 48))
        );
        let partial = AimFrame {
            fish: &[[684.5, 317.]],
            ring: Some([653., 280.]),
            hit: true,
            ..first
        };
        assert_eq!(s.aim(580, 127, 33, partial), Some(Input::Delay(0)));
        let settled = AimFrame {
            fish: &[[683.5, 318.]],
            ring: Some([677., 304.]),
            ..partial
        };
        assert_eq!(s.aim(681, 228, 48, settled), Some(Input::Release));
    }

    #[test]
    fn lead_a_swimmer_on_the_opening_drag_without_adding_a_frame() {
        let mut s = held();
        for (t, since, age, x, y, heading) in [
            (242, 212, 42, 633., 197., Some(Heading::Left)),
            (289, 259, 51, 632., 204.5, None),
            (338, 308, 32, 629., 220., Some(Heading::Left)),
        ] {
            let fish = [[x, y]];
            s.aim(
                t,
                since,
                age,
                AimFrame {
                    fish: &fish,
                    heading,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let opening = AimFrame {
            fish: &[[623.5, 228.5]],
            ring: Some([626., 228.5]),
            heading: Some(Heading::Left),
            hit: false,
        };
        // The newest observations are only 33 ms apart. The tail has been
        // visible across 139 ms and the fish has already travelled 9.5 px.
        assert_eq!(
            s.aim(389, 359, 50, opening),
            Some(Input::Drag([2117, 790], 48))
        );
    }

    #[test]
    fn a_glint_can_hide_the_tail_during_the_drag() {
        let mut s = held();
        for (now, since, age, x, y, heading) in [
            (231, 210, 28, 684., 209., None),
            (280, 259, 30, 678., 217.5, None),
            (325, 304, 49, 673., 224.5, Some(Heading::Left)),
        ] {
            s.aim(
                now,
                since,
                age,
                AimFrame {
                    heading,
                    fish: &[[x, y]],
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let drag = scene(false, Some([703., 241.]), &[[670.5, 222.5]]);
        assert!(matches!(s.aim(378, 357, 34, drag), Some(Input::Drag(..))));
        let partial = scene(false, Some([696., 250.]), &[[663.5, 239.5]]);
        assert_eq!(s.aim(468, 81, 35, partial), Some(Input::Delay(0)));
        let hit = AimFrame {
            hit: true,
            heading: Some(Heading::Left),
            fish: &[[654.5, 244.5]],
            ring: Some([681., 257.]),
        };
        // The camera has only shown part of the first drag. Check
        // again before releasing behind the head or dragging twice.
        assert_eq!(s.aim(513, 126, 46, hit), Some(Input::Delay(0)));
        let settled = AimFrame {
            ring: Some([660., 248.]),
            ..hit
        };
        assert_eq!(s.aim(597, 210, 40, settled), Some(Input::Release));
    }

    #[test]
    fn changed_or_unreliable_target_never_biases_a_solid_hit() {
        for (t, x, heading) in [
            (250, 588., Some(Heading::Left)),
            (315, 510., Some(Heading::Left)),
            (505, 588., Some(Heading::Left)),
            (315, 588., Some(Heading::Right)),
            (315, 588., None),
        ] {
            let mut s = held();
            let fish = [[x, 300.]];
            let first = AimFrame {
                fish: &fish,
                heading,
                ..Default::default()
            };
            s.aim(250, 250, 30, first).unwrap();
            let hit = AimFrame {
                fish: &[[588., 300.]],
                heading: Some(Heading::Left),
                ring: Some([619., 296.]),
                hit: true,
            };
            assert_eq!(s.aim(t, t, 30, hit), Some(Input::Release));
        }
    }

    #[test]
    fn recenter_once_on_the_near_edge_of_a_single_shadow() {
        // The two missed casts at 2156 s and 2244 s both had solid rings.
        for (ring, shadow) in [([579., 306.], [610., 288.]), ([695., 264.], [687., 222.5])] {
            let mut s = held();
            let frame = scene(true, Some(ring), std::slice::from_ref(&shadow));
            assert!(matches!(s.aim(660, 260, 40, frame), Some(Input::Drag(..))));
            assert_eq!(s.aim(750, 90, 50, frame), Some(Input::Delay(0)));
            assert_eq!(s.aim(870, 210, 40, frame), Some(Input::Release));
        }
    }

    #[test]
    fn accept_schools_occlusion_and_incoming_hits_without_retargeting() {
        let school = [[687., 222.5], [678., 213.]];
        for fish in [&school[..], &[], &[[687., 306.]]] {
            let frame = scene(true, Some([695., 264.]), fish);
            assert_eq!(held().aim(660, 260, 40, frame), Some(Input::Release));
        }
    }

    #[test]
    fn a_stalled_reticle_cannot_trap_a_held_rod() {
        let mut s = held();
        for t in (450..8000).step_by(200) {
            if s.aim(
                t,
                200,
                40,
                scene(false, Some([650., 235.]), &[[450., 230.]]),
            ) == Some(Input::Release)
            {
                return;
            }
        }
        panic!("held past the cast limit");
    }
}
