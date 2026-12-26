//! Recenter gradually on a bend without interrupting the walking pointer.
use petit_hud::Gesture;

#[derive(Default)]
pub(super) struct Camera {
    start: u64,
    offset: i32,
    cooldown: u64,
    pub point: Option<[i32; 2]>,
}

impl Camera {
    /// A second finger drags only on a visible, unobstructed coast. End it
    /// immediately when the target changes or the shore crosses the center.
    pub(super) fn follow(&mut self, now: u64, heading: Option<[f32; 2]>) {
        let Some([x, y]) = heading else {
            self.stop(now);
            return;
        };
        let angle = x.atan2(-y).to_degrees();
        if self.point.is_none() {
            if now < self.cooldown || angle.abs() < 23. {
                return;
            }
            self.start = now;
            // Leave a small dead band to avoid steering back and forth.
            self.offset = ((angle - angle.signum() * 6.) * 5.3).round() as i32;
        }
        let elapsed = now.saturating_sub(self.start);
        if angle.abs() < 5. || angle * self.offset as f32 <= 0. || elapsed > 235 {
            self.stop(now);
            return;
        }
        let progress = (elapsed as f32 / 185.).min(1.);
        let delta = (progress * self.offset as f32).round() as i32;
        self.point = Some([1340 + delta, 480]);
    }

    fn stop(&mut self, now: u64) {
        if self.point.take().is_some() {
            self.cooldown = now.saturating_add(360);
        }
    }
}

/// A large turn or a missing shore still needs a stationary camera sweep.
/// Resume sensing promptly rather than sleeping through the next second.
pub(super) fn sweep(angle: f32) -> Gesture {
    let mut gesture = petit_hud::turn(angle);
    if gesture.duration != 0 {
        gesture.duration = 260;
        gesture.settle = 170;
    }
    gesture
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_pan_starts_at_the_anchor_and_ends_before_the_heading_overshoots() {
        let mut camera = Camera::default();
        let left = Some([-0.5, -0.866]);
        camera.follow(0, left);
        assert_eq!(camera.point, Some([1340, 480]));
        camera.follow(92, left);
        assert!(matches!(camera.point,Some([x,480]) if (1270..1290).contains(&x)));
        camera.follow(151, Some([0.1, -1.]));
        assert_eq!(camera.point, None);
        camera.follow(300, left);
        assert_eq!(camera.point, None);
        camera.follow(580, left);
        assert!(camera.point.is_some());
        camera.follow(620, None);
        assert_eq!(camera.point, None);
    }
}
