//! Desktop patrol detections use the center-cropped 1280 x 720 reference view.
pub mod steering;
pub mod verification;

use petit_task::patrol::TargetLock;

#[derive(Default)]
pub struct Sightings {
    lock: TargetLock,
}

fn normalized([x, y]: [f32; 2]) -> [f32; 2] {
    [x / 1280., y / 720.]
}

impl Sightings {
    pub fn select(&self, points: &[[f32; 2]]) -> Option<usize> {
        self.lock
            .select(points.iter().copied().map(normalized).enumerate())
    }

    pub fn pending(&self) -> bool {
        self.lock.pending()
    }

    pub fn observe(&mut self, x: f32, y: f32) -> bool {
        self.lock.observe(normalized([x, y]))
    }

    pub fn miss(&mut self) {
        self.lock.miss();
    }

    pub fn reset(&mut self) {
        self.lock.reset();
    }
}

#[test]
fn rank_swap_keeps_the_fish_under_verification() {
    let mut sightings = Sightings::default();
    let left = [520., 250.];
    let right = [760., 250.];
    assert_eq!(sightings.select(&[left, right]), Some(0));
    assert!(!sightings.observe(left[0], left[1]));
    let next = [right, [530., 258.]];
    let i = sightings.select(&next).unwrap();
    assert_eq!(i, 1);
    assert!(sightings.observe(next[i][0], next[i][1]));
}
