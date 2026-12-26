//! Judge an input only after its effect reaches a fresh capture.
use petit_game::{AimCamera, FlickMotion, ReticleResponse};

pub(super) enum Feedback {
    Wait(u64),
    Settled {
        learn: bool,
        clamped: bool,
        overshot: bool,
        timed_out: bool,
    },
}

#[derive(Default)]
pub(super) struct Response {
    deadline: u64,
    waiting_frames: u8,
    samples: u8,
    last: Option<[f64; 2]>,
    previous_gap: Option<f64>,
    pixels: Vec<[u8; 3]>,
    unstable: bool,
}

fn distance([x, y]: [f64; 2], [u, v]: [f64; 2]) -> f64 {
    (x - u).hypot(y - v)
}

pub(super) struct Input {
    pub motion: FlickMotion,
    pub near: bool,
}

impl Input {
    pub fn sent(&self) -> [i32; 2] {
        self.motion.sent.map(|n| n as i32)
    }

    fn response(
        &self,
        gains: [f64; 2],
        ring: [f64; 2],
        shift: [f64; 2],
    ) -> Option<ReticleResponse> {
        ReticleResponse::measure(gains, self.sent(), self.travel(ring, shift))
    }

    pub fn clamped(&self, gains: [f64; 2], ring: [f64; 2], shift: [f64; 2]) -> bool {
        self.response(gains, ring, shift)
            .is_some_and(|r| r.clamped(self.near, distance(ring, self.motion.before.reticle_xy)))
    }

    pub fn travel(&self, ring: [f64; 2], shift: [f64; 2]) -> [i32; 2] {
        let origin = self.motion.before.reticle_xy;
        std::array::from_fn(|i| (ring[i] - origin[i] - shift[i]).round_ties_even() as i32)
    }
}

pub(super) struct Sample<'a> {
    pub now: u64,
    pub view: &'a [u8],
    pub ring: [f64; 2],
    pub hit: bool,
    pub camera: &'a AimCamera,
}

impl Response {
    pub fn sent(&mut self, now: u64) {
        self.deadline = now.saturating_add(450);
        self.waiting_frames = 0;
        self.samples = 0;
        self.last = None;
        self.previous_gap = None;
        self.unstable = false;
        self.pixels.clear();
    }

    fn repeated(&mut self, frame: &[u8]) -> bool {
        let mut same = !self.pixels.is_empty();
        let samples = frame
            .as_chunks::<{ 1280 * 3 }>()
            .0
            .iter()
            .step_by(16)
            .flat_map(|row| row.as_chunks::<3>().0.iter().step_by(16).copied());
        if same {
            for (old, new) in self.pixels.iter_mut().zip(samples) {
                same &= *old == new;
                *old = new;
            }
        } else {
            self.pixels.reserve(80 * 45);
            self.pixels.extend(samples);
        }
        same
    }

    pub fn observe(&mut self, input: &Input, gains: [f64; 2], sample: Sample<'_>) -> Feedback {
        let Sample {
            now,
            view,
            ring,
            hit,
            camera,
        } = sample;
        let before = input.motion.before;
        let response = input.response(gains, ring, camera.move_shift());
        let clamped =
            response.is_some_and(|r| r.clamped(input.near, distance(ring, before.reticle_xy)));
        // Never replay a delta against a frame that still shows the old ring.
        // If the response times out, recompute from the current observation
        // without teaching the delayed movement to the session model.
        let late = !hit && response.is_some_and(|r| r.awaiting(input.near));
        if late {
            self.waiting_frames = self.waiting_frames.saturating_add(1);
            if now < self.deadline {
                return Feedback::Wait(15);
            }
            // A single delayed capture cannot establish a stationary ring.
            if self.waiting_frames < 3 {
                self.deadline = now.saturating_add(225);
                return Feedback::Wait(15);
            }
        }
        if !input.motion.direct || late {
            return Feedback::Settled {
                learn: !late && !clamped,
                clamped,
                overshot: false,
                timed_out: late,
            };
        }

        let shift = camera.move_shift();
        let goal = std::array::from_fn(|i| before.fish_xy[i] + shift[i]);
        let gap = distance(ring, goal);
        let step = camera.last_step();
        let drift = self.last.map_or(0., |old| {
            let projected = [old[0] + step[0], old[1] + step[1]];
            distance(ring, projected)
        });
        let repeated = self.repeated(view) && self.last == Some(ring);
        let moving = drift > 8.;
        let pan = step[0].hypot(step[1]) > 10.;
        self.samples += 1;
        self.unstable |= self.previous_gap.is_some_and(|prev| gap - prev >= 24.);
        let far = self.samples >= 2 && gap > 50. && drift <= 18.;
        let waiting = !hit && (self.last.is_none() || repeated || pan || (moving && !far));
        if waiting && self.samples < 8 {
            self.last = Some(ring);
            self.previous_gap = Some(gap);
            return Feedback::Wait(if moving || gap <= 50. { 65 } else { 30 });
        }
        let overshot = !hit
            && (0..2).any(|i| {
                let error = ring[i] - goal[i];
                (before.reticle_xy[i] - before.fish_xy[i]) * error < 0. && error.abs() > 8.
            });
        Feedback::Settled {
            learn: !(waiting || self.unstable || moving || repeated || clamped),
            clamped,
            overshot,
            timed_out: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_game::FlickObservation;
    fn direct() -> Input {
        Input {
            motion: FlickMotion {
                before: FlickObservation {
                    frame_id: 1,
                    captured_at: 1.,
                    track_epoch: 0,
                    reticle_xy: [500., 340.],
                    fish_xy: [720., 340.],
                    red: false,
                    association_valid: true,
                },
                sent: [800, 0],
                aim_y: 340.,
                frame_h: 720.,
                vertical_scale: 1.,
                expected: [200., 0.],
                direct: true,
                probing: false,
                retry: false,
                speed: [0.; 2],
                perspective: 0.,
            },
            near: false,
        }
    }

    #[test]
    fn subtract_background_translation_before_measuring_travel() {
        assert_eq!(direct().travel([600., 260.], [-100., -80.]), [200, 0]);
    }

    #[test]
    fn wait_for_forward_progress_and_a_fresh_stationary_ring() {
        let mut r = Response::default();
        r.sent(1000);
        let camera = AimCamera::default();
        let check = |r: &mut Response, t, x, byte| {
            r.observe(
                &direct(),
                [4.; 2],
                Sample {
                    now: t,
                    ring: [x, 340.],
                    hit: false,
                    view: &[byte; 1280 * 3],
                    camera: &camera,
                },
            )
        };
        assert!(matches!(check(&mut r, 1095, 500., 1), Feedback::Wait(15)));
        assert!(matches!(check(&mut r, 1130, 683., 2), Feedback::Wait(65)));
        assert!(matches!(check(&mut r, 1210, 683., 2), Feedback::Wait(65)));
        assert!(matches!(
            check(&mut r, 1290, 685., 3),
            Feedback::Settled { learn: true, .. }
        ));
        r.sent(2000);
        for (time, pixel) in [(2450, 4), (2470, 5), (2674, 6)] {
            assert!(matches!(
                check(&mut r, time, 500., pixel),
                Feedback::Wait(15)
            ));
        }
        assert!(matches!(
            check(&mut r, 2675, 500., 7),
            Feedback::Settled {
                learn: false,
                timed_out: true,
                clamped: true,
                ..
            }
        ));
    }
}
