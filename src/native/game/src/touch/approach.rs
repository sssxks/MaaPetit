//! Turn a confirmed target into a live walk along the beach. Normalized
//! observations are converted to the same reference view as the rod.
use petit_task::Shore;

pub(super) struct Approach {
    start: u64,
    last_seen: u64,
    target: [f32; 2],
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
            start: now,
            last_seen: now,
            target,
            face_since: None,
            side: 0.,
        }
    }

    pub(super) fn advance(
        &mut self,
        now: u64,
        shore: Shore,
        candidates: impl Iterator<Item = [f32; 2]>,
    ) -> Step {
        // Keep the same shadow when two nearby detections swap rank.
        let distance = |p: &[f32; 2]| (p[0] - self.target[0]).hypot(p[1] - self.target[1]);
        let target = candidates
            .filter(|p| distance(p) < 0.12)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        if let Some(p) = target {
            self.target = p;
            self.last_seen = now;
        } else if now.saturating_sub(self.last_seen) >= 110 {
            return Step::Lost;
        }

        let [x, y] = shore.normal;
        let dx = self.target[0] * 1280. - 640.;
        let dy = self.target[1] * 720. - 420.;
        // Approach the closest point on the local tangent. Only spend the
        // available strip of dry beach on moving directly toward the water.
        let along = dx * y - dy * x;
        let depth = dx * x + dy * y;
        let room = 720. * shore.distance - 68.;
        let forward = (depth - 225.).min(room).clamp(-40., 145.);
        if self.face_since.is_none()
            && now.saturating_sub(self.start) < 1150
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
