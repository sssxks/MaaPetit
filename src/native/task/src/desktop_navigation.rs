use std::f64::consts::PI;

#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    KeepChecking,
    Warn,
    TurnAround,
}

pub struct LandmarkMatch {
    pub inliers: usize,
    pub dy_px: f64,
    pub dx_px: f64,
    pub angle_deg: f64,
}

impl LandmarkMatch {
    pub fn progress(&self, walked_s: f64, legacy: bool, warned: bool) -> Progress {
        // Project the chord onto the mid-turn heading. A sideways slide with
        // no camera rotation still counts only its forward component.
        let forward = if legacy {
            self.dy_px
        } else {
            let half = self.angle_deg * (PI / 180.0) * 0.5;
            self.dy_px * half.cos() - self.dx_px * half.sin()
        };
        if forward / walked_s <= 20.0 {
            let pinned = self.inliers >= 20 && self.dy_px <= 12.0 && self.dx_px.abs() <= 18.0;
            if warned || pinned {
                return Progress::TurnAround;
            }
            return Progress::Warn;
        }
        Progress::KeepChecking
    }
}

pub fn motion_stall(
    previous: u32,
    motion: f64,
    coast_ahead: bool,
    following_pier: bool,
) -> (u32, bool) {
    let threshold = if coast_ahead || following_pier {
        1.8
    } else {
        2.8
    };
    let ticks = if motion < threshold {
        previous.saturating_add(1)
    } else {
        0
    };
    (ticks, ticks >= 5)
}
