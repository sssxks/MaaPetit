//! Desktop patrol detections use the center-cropped 1280 x 720 reference view.
use petit_task::patrol::TargetLock;

#[derive(Default)]
pub struct Sightings {
    lock: TargetLock,
}

impl Sightings {
    pub fn pending(&self) -> bool {
        self.lock.pending()
    }

    pub fn observe(&mut self, x: f32, y: f32) -> bool {
        self.lock.observe([x / 1280., y / 720.])
    }

    pub fn miss(&mut self) {
        self.lock.miss();
    }

    pub fn reset(&mut self) {
        self.lock.reset();
    }
}
