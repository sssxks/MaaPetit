//! Desktop patrol detections use the center-cropped 1280 x 720 reference view.
pub(super) mod bank;
pub(super) mod camera;
pub(super) mod flick;
pub(super) mod pond;
pub(super) mod response;
pub(super) mod samples;
pub(super) mod servo;
pub(super) mod shadow;
pub mod steering;
pub(super) mod swim;
pub(super) mod tree;
pub mod verification;

use petit_task::TargetLock;

#[derive(Default)]
pub struct Sightings {
    lock: TargetLock,
}

fn normalized([x, y]: [f32; 2]) -> [f32; 2] {
    [x / 1280., y / 720.]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Approach {
    Distant,
    Watch,
    Brake,
    Verify,
}

impl Sightings {
    pub fn pending(&self) -> bool {
        self.lock.pending()
    }

    /// Ordered shadow centers and player distances in reference pixels.
    /// Brake on the first close sighting before momentum carries us past it.
    pub fn track(&mut self, points: &[[f32; 3]]) -> Option<(usize, Approach)> {
        let candidates = points
            .iter()
            .map(|&[x, y, _]| normalized([x, y]))
            .enumerate();
        let Some(i) = self.lock.select(candidates) else {
            self.lock.miss();
            return None;
        };
        let [x, y, distance] = points[i];
        let action = if y < 180. && distance > 400. {
            self.lock.miss();
            Approach::Distant
        } else if self.lock.observe(normalized([x, y])) {
            Approach::Verify
        } else if y >= 230. || distance <= 400. {
            Approach::Brake
        } else {
            Approach::Watch
        };
        Some((i, action))
    }

    pub fn reset(&mut self) {
        self.lock.reset();
    }
}

#[test]
fn rank_swap_keeps_the_fish_under_verification() {
    let mut sightings = Sightings::default();
    let left = [520., 250., 210.];
    let right = [760., 250., 210.];
    assert_eq!(sightings.track(&[left, right]), Some((0, Approach::Brake)));
    assert_eq!(sightings.track(&[]), None);
    assert_eq!(
        sightings.track(&[right, [530., 258., 202.]]),
        Some((1, Approach::Verify))
    );
    assert!(!sightings.pending());
}

#[test]
fn approach_uses_both_depth_and_player_distance() {
    let mut sightings = Sightings::default();
    assert_eq!(
        sightings.track(&[[230., 179., 476.]]),
        Some((0, Approach::Distant))
    );
    assert_eq!(
        sightings.track(&[[230., 180., 475.]]),
        Some((0, Approach::Watch))
    );
    assert_eq!(
        sightings.track(&[[640., 150., 270.]]),
        Some((0, Approach::Brake))
    );
}
