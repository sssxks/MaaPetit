//! Feedback from a rod drag usually reaches the display one observation late.
//! Use delivery times, not loop counts: changing detector speed changes the lag.
use super::{Input, Session};
use petit_hud::{Center, ROD_BUTTON, aim_offset, drag_offset};
use petit_task::{CastObservation, Command, Request};

struct Drag {
    at: u64,
    error: Center,
    response: Center,
}

impl Drag {
    fn visible(&self, since: u64, error: Option<Center>) -> bool {
        // A clipped drag, lost fish or stalled render must never deadlock the rod.
        if since >= 155 {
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

pub(super) struct Aim {
    point: [i32; 2],
    opening: Option<(u64, f64)>,
    velocity: Center,
    pending: Option<Drag>,
}

impl Default for Aim {
    fn default() -> Self {
        Self {
            point: ROD_BUTTON,
            opening: None,
            velocity: [0.; 2],
            pending: None,
        }
    }
}

impl Aim {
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
                    if (40..=300).contains(&elapsed) {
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
        let lead = (age.min(120) + 150) as f64;
        let target = [
            error[0] + (self.velocity[0] * lead).clamp(-32., 32.),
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
    pub fn aim(
        &mut self,
        now: u64,
        since: u64,
        age: u64,
        hit: bool,
        ring: Option<Center>,
        fish: &[Center],
    ) -> Option<Input> {
        if !self.continuous || self.request() != Request::Aim {
            return None;
        }
        let at = now.saturating_sub(age);
        let error = ring.and_then(|r| aim_offset(r, fish));
        if !self
            .aim
            .observe(at, since.saturating_sub(age), fish, error, hit)
        {
            return Some(Input::Delay(0));
        }
        let obs = CastObservation {
            hit,
            fish: !fish.is_empty(),
            ..Default::default()
        };
        let command = self.frame(now, obs, true, since, ring.is_some())?;
        match (command, error) {
            (Command::Adjust, Some(error)) => Some(self.aim.adjust(at, age, error)),
            (Command::Adjust, None) => Some(Input::Delay(60)),
            _ => Some(self.input(command)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_task::{Mode, Run};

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
    fn follow_a_leftward_shadow_without_doubling_the_first_drag() {
        // Empty cast at 53.6 s. The second frame still showed the old ring.
        let mut s = held();
        for (t, x) in [(292, 566.), (375, 555.)] {
            s.aim(t, t, 70, false, None, &[[x, 200.]]).unwrap();
        }
        let drag = s.aim(462, 462, 70, false, Some([652., 237.]), &[[542., 236.]]);
        assert!(matches!(drag, Some(Input::Drag([2025..=2060, _], _))));
        assert_eq!(
            s.aim(599, 137, 70, false, Some([650., 259.]), &[[528., 260.]]),
            Some(Input::Delay(0))
        );
        assert_eq!(
            s.aim(689, 227, 70, true, Some([564., 270.]), &[[559., 268.]]),
            Some(Input::Release)
        );
    }

    #[test]
    fn a_crossing_during_a_pending_drag_does_not_release_a_stale_hit() {
        let mut s = held();
        let first = s.aim(463, 463, 70, false, Some([750., 247.]), &[[693., 204.]]);
        assert!(matches!(first, Some(Input::Drag(..))));
        assert_eq!(
            s.aim(606, 143, 70, false, Some([731., 276.]), &[[668., 218.]]),
            Some(Input::Delay(0))
        );
        // A transient hit can also be seen before the command reaches the game.
        assert_eq!(
            s.aim(615, 152, 124, true, Some([731., 276.]), &[[731., 276.]]),
            Some(Input::Delay(0))
        );
        assert_eq!(
            s.aim(743, 280, 70, true, Some([684., 266.]), &[[673., 228.]]),
            Some(Input::Release)
        );
    }

    #[test]
    fn release_an_incoming_solid_hit_without_waiting_for_camera_follow() {
        let mut s = held();
        let first = s.aim(432, 432, 70, false, Some([550., 240.]), &[[620., 291.]]);
        assert!(matches!(first, Some(Input::Drag(..))));
        assert_eq!(
            s.aim(624, 182, 67, true, Some([592., 260.]), &[[620., 292.]]),
            Some(Input::Release)
        );
    }

    #[test]
    fn a_stalled_reticle_cannot_trap_a_held_rod() {
        let mut s = held();
        for t in (450..8000).step_by(200) {
            if s.aim(t, 200, 40, false, Some([650., 235.]), &[[450., 230.]]) == Some(Input::Release)
            {
                return;
            }
        }
        panic!("held past the cast limit");
    }
}
