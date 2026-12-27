//! Turn a confirmed target into a live walk along the beach. Normalized
//! observations are converted to the same reference view as the rod.
use petit_task::Shore;

#[derive(Clone, Copy)]
pub(super) struct Sighting {
    pub at: u64,
    pub point: [f32; 2],
}

impl Sighting {
    fn distance(self, [x, y]: [f32; 2]) -> f32 {
        (x - self.point[0]).hypot(y - self.point[1])
    }

    pub fn matches(self, point: [f32; 2]) -> bool {
        self.distance(point) < 0.12
    }
}

// A disappearing box behind us can repeatedly pull us back along the
// same stretch. This is a local screen-space hint, not a fish identity.
#[derive(Default)]
pub(super) struct Retries {
    first: Option<(Sighting, u8)>,
    skip: Option<Sighting>,
}

impl Retries {
    pub fn lost(&mut self, start: Sighting) {
        let Some((first, count)) = self.first.as_mut().filter(|(first, _)| {
            start.at.saturating_sub(first.at) <= 6000 && first.matches(start.point)
        }) else {
            self.first = Some((start, 1));
            return;
        };
        *count += 1;
        if *count >= 3 {
            self.skip = Some(Sighting {
                at: start.at,
                point: first.point,
            });
            self.first = None;
        }
    }

    pub fn skip(&self, now: u64, point: [f32; 2]) -> bool {
        self.skip
            .is_some_and(|area| now.saturating_sub(area.at) < 4500 && area.matches(point))
    }
}

pub(super) struct Approach {
    pub start: Sighting,
    pub last: Sighting,
    progress: (u64, f32),
    face_since: Option<u64>,
    side: f32,
}

pub(super) enum Step {
    Walk([f32; 2]),
    Ready,
    Lost,
}

impl Approach {
    pub(super) fn new(now: u64, target: [f32; 2]) -> Self {
        Self {
            start: Sighting {
                at: now,
                point: target,
            },
            last: Sighting {
                at: now,
                point: target,
            },
            progress: (now, f32::INFINITY),
            face_since: None,
            side: 0.,
        }
    }

    pub(super) fn facing(&self) -> bool {
        self.face_since.is_some()
    }

    pub(super) fn advance(
        &mut self,
        now: u64,
        shore: Shore,
        candidates: impl Iterator<Item = [f32; 2]>,
    ) -> Step {
        // Keep the same shadow when two nearby detections swap rank.
        let target = candidates
            .filter(|&p| self.last.matches(p))
            .min_by(|&a, &b| self.last.distance(a).total_cmp(&self.last.distance(b)));
        if let Some(point) = target {
            self.last = Sighting { at: now, point };
        } else if now.saturating_sub(self.last.at) >= 110 {
            return Step::Lost;
        }

        let [x, y] = shore.normal;
        let dx = self.last.point[0] * 1280. - 640.;
        let dy = self.last.point[1] * 720. - 420.;
        // Approach the closest point on the local tangent. Only spend the
        // available strip of dry beach on moving directly toward the water.
        let along = dx * y - dy * x;
        let depth = dx * x + dy * y;
        let room = 720. * shore.distance - 68.;
        let mut forward = (depth - 225.).min(room).clamp(-40., 145.);
        // Ignore a few pixels of box jitter. Give a steadily closing target
        // extra travel, but do not keep pushing into the same strip of surf.
        let remaining = along.abs().max(forward);
        if target.is_some() && remaining + 18. < self.progress.1 {
            self.progress = (now, remaining);
        }
        let stuck = now.saturating_sub(self.progress.0);
        if stuck >= 300 && along.abs() > 110. && room < 55. {
            forward = -0.75 * along.abs();
        }
        if self.face_since.is_none()
            && now.saturating_sub(self.start.at) < 2100
            && stuck < 580
            && (along.abs() > 75. || forward > 38.)
            && self.side * along >= 0.
        {
            if along.abs() > 75. {
                self.side = along.signum();
            }
            return Step::Walk([y * along + x * forward, -x * along + y * forward]);
        }
        // Rotate toward the shadow on the same pointer. Never reverse
        // course chasing it past the point we just reached.
        let since = *self.face_since.get_or_insert(now);
        if now.saturating_sub(since) >= 160 && target.is_some() {
            Step::Ready
        } else {
            Step::Walk([dx, dy.min(-110.)])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shore() -> Shore {
        Shore {
            normal: [0., -1.],
            distance: 0.1,
            pier_offset: None,
        }
    }
    fn point(x: f32) -> [f32; 2] {
        [x / 1280., 180. / 720.]
    }
    #[test]
    fn distant_misses_do_not_accumulate_and_a_skipped_patch_expires() {
        let mut retries = Retries::default();
        let p = point(880.);
        for at in [0, 1000, 7010, 9000] {
            retries.lost(Sighting { at, point: p });
            assert!(!retries.skip(at, p));
        }
        retries.lost(Sighting {
            at: 11000,
            point: p,
        });
        assert!(retries.skip(12500, point(840.)));
        assert!(!retries.skip(12500, point(600.)));
        assert!(!retries.skip(15500, p));
    }

    #[test]
    fn follow_the_closer_landing_spot_and_face_the_same_shadow() {
        let mut a = Approach::new(0, point(366.));
        for (t, x) in [(0, 366.), (200, 460.), (350, 553.)] {
            assert!(
                matches!(a.advance(t, shore(), [point(750.),point(x)].into_iter()),
                Step::Walk([dx,dy]) if dx < -75. && dy.abs() < 6.)
            );
        }
        assert!(matches!(a.advance(400, shore(), [point(590.)].into_iter()),
            Step::Walk([x,y]) if x < 0. && y < -200.));
        assert!(matches!(
            a.advance(580, shore(), [point(605.)].into_iter()),
            Step::Ready
        ));
    }
    #[test]
    fn a_shadow_still_getting_closer_after_a_second_is_worth_the_last_steps() {
        let mut a = Approach::new(0, point(216.));
        for (ms, x) in [
            (0, 216.),
            (300, 260.),
            (600, 290.),
            (900, 315.),
            (1200, 348.),
            (1500, 446.),
        ] {
            assert!(
                matches!(a.advance(ms,shore(),[point(x)].into_iter()),Step::Walk([dx,_]) if dx < -100.)
            );
        }
        assert!(matches!(
            a.advance(1780, shore(), [point(530.)].into_iter()),
            Step::Walk(_)
        ));
        assert!(matches!(
            a.advance(1920, shore(), [point(590.)].into_iter()),
            Step::Walk(_)
        ));
        assert!(matches!(
            a.advance(2110, shore(), [point(620.)].into_iter()),
            Step::Ready
        ));
    }

    #[test]
    fn skirt_a_blocked_bank_then_face_the_fish_without_waiting_for_the_limit() {
        let mut a = Approach::new(0, point(466.));
        let shore = Shore {
            distance: 0.12,
            ..shore()
        };
        let mut step = |now| a.advance(now, shore, [point(466.)].into_iter());
        assert!(matches!(step(0),Step::Walk([_,y]) if y <= 0.));
        assert!(matches!(step(340),Step::Walk([_,y]) if y > 100.));
        assert!(matches!(step(600),Step::Walk([_,y]) if y < -100.));
        assert!(matches!(step(790), Step::Ready));
    }

    #[test]
    fn do_not_chase_another_school_or_walk_forever_after_a_miss() {
        let mut a = Approach::new(0, point(366.));
        assert!(matches!(
            a.advance(50, shore(), std::iter::empty()),
            Step::Walk(_)
        ));
        assert!(matches!(
            a.advance(120, shore(), [point(780.)].into_iter()),
            Step::Lost
        ));
        let mut a = Approach::new(0, point(366.));
        for t in [0, 500, 1200] {
            assert!(matches!(
                a.advance(t, shore(), [point(366.)].into_iter()),
                Step::Walk(_)
            ));
        }
        assert!(matches!(
            a.advance(1400, shore(), [point(366.)].into_iter()),
            Step::Ready
        ));
    }
}
