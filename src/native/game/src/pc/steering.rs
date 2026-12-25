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

pub struct Water {
    pub ocean_ratio: f64,
    pub corridor_ratio: f64,
}

impl Water {
    pub fn nudge_budget(
        &self,
        contour: bool,
        repeated_stall: bool,
        since_nudge_s: f64,
        cooldown_s: f64,
        shore_distance_px: Option<f64>,
    ) -> (u8, f64) {
        if repeated_stall || since_nudge_s < cooldown_s {
            return (0, 0.12);
        }
        if !contour {
            return (if self.ocean_ratio < 0.10 { 0 } else { 3 }, 0.12);
        }
        // A dry corridor far from the waterline indicates a land dead end.
        let dead_end = self.corridor_ratio < 0.15 && shore_distance_px.is_some_and(|d| d >= 95.0);
        (
            if self.ocean_ratio < 0.14 || dead_end {
                0
            } else {
                1
            },
            0.14,
        )
    }
}

pub struct Bend {
    pub front_ocean_ratio: f64,
    pub corridor_ratio: f64,
    pub ahead_x_px: Option<f64>,
    pub side_x_px: Option<f64>,
}

impl Bend {
    pub fn correct_px(&self, ocean_left: bool, error_px: f64, legacy: bool) -> f64 {
        let inland = if ocean_left { 1.0 } else { -1.0 };
        let sharp = self
            .ahead_x_px
            .zip(self.side_x_px)
            .is_some_and(|(ahead, side)| (ahead - side) * inland >= 240.0);
        if !legacy
            && self.front_ocean_ratio >= 0.58
            && (self.corridor_ratio >= 0.45 || (self.corridor_ratio >= 0.35 && sharp))
            && error_px * inland < 230.0
        {
            inland * error_px.abs().max(230.0)
        } else if self.front_ocean_ratio >= 0.68 && error_px * inland < 145.0 {
            inland * error_px.abs().max(165.0)
        } else {
            error_px
        }
    }
}

pub struct Turn {
    pub pivot: bool,
    pub seaward: bool,
    /// Signed relative yaw command in controller units, positive to the right.
    pub yaw_delta: i32,
}

impl Turn {
    fn new(pivot: bool, seaward: bool, delta: f64, limit: i32) -> Self {
        let yaw = (delta.round_ties_even() as i32).clamp(-limit, limit);
        Self {
            pivot,
            seaward,
            yaw_delta: if yaw.abs() < 12 { 0 } else { yaw },
        }
    }

    pub fn shoreline(ocean_left: bool, error_px: f64, previous_px: f64, legacy: bool) -> Self {
        let outward = if ocean_left { -error_px } else { error_px };
        let seaward = outward > if legacy { 215.0 } else { 165.0 };
        if seaward || error_px.abs() > 215.0 {
            return Self::new(true, seaward, error_px * 0.5, 260);
        }
        let (gain, cap) = if error_px.abs() <= 38.0 {
            (0.0, 145)
        } else if previous_px * error_px < 0.0 && previous_px.abs() < 180.0 {
            (0.20, 145)
        } else if !legacy && error_px.abs() >= 95.0 && previous_px * error_px > 0.0 {
            (0.42, 165)
        } else {
            (0.28, 145)
        };
        Self::new(false, false, error_px * gain, cap)
    }

    pub fn contour(ocean_left: bool, bearing_deg: f64, previous_deg: f64) -> Self {
        if bearing_deg.abs() > 55.0 {
            return Self::new(
                true,
                ocean_left == (bearing_deg < 0.0),
                bearing_deg * 4.5,
                260,
            );
        }
        let (gain, cap) = if bearing_deg.abs() <= 5.5 {
            (0.0, 155)
        } else if previous_deg * bearing_deg < 0.0 && previous_deg.abs() < 35.0 {
            (2.0, 155)
        } else if bearing_deg.abs() >= 16.0 && previous_deg * bearing_deg > 0.0 {
            (3.6, 195)
        } else {
            (2.6, 155)
        };
        Self::new(false, false, bearing_deg * gain, cap)
    }
}

pub enum Course {
    Shoreline {
        error_px: Option<f64>,
    },
    Contour {
        bearing_deg: f64,
        preview_deg: f64,
        lane_distance_px: f64,
    },
}

pub enum StraightTicks {
    Previous(u32),
    IncludingCurrent(u32),
}

pub struct Pace {
    pub running: bool,
    pub can_run: bool,
    pub pier_seen: bool,
    pub bypassing_pier: bool,
    pub always: bool,
}

impl Course {
    fn clear(&self, water: &Water, running: bool) -> bool {
        let (min_ocean, max_corridor) = if running { (0.14, 0.28) } else { (0.18, 0.18) };
        if water.ocean_ratio < min_ocean || water.corridor_ratio >= max_corridor {
            return false;
        }
        match *self {
            Self::Shoreline { error_px } => {
                error_px.is_none_or(|e| e.abs() <= if running { 125.0 } else { 95.0 })
            }
            Self::Contour {
                bearing_deg,
                preview_deg,
                lane_distance_px,
            } => {
                let (angle, preview, distance) = if running {
                    (18.0, 25.0, 150.0)
                } else {
                    (12.0, 18.0, 110.0)
                };
                bearing_deg.abs() <= angle
                    && preview_deg.abs() <= preview
                    && lane_distance_px <= distance
            }
        }
    }

    pub fn sprint(&self, water: Water, ticks: StraightTicks, pace: Pace) -> (u32, bool) {
        let Pace {
            running,
            can_run,
            pier_seen,
            bypassing_pier,
            always,
        } = pace;
        let straight = match ticks {
            StraightTicks::IncludingCurrent(n) => n,
            StraightTicks::Previous(n) if can_run && !pier_seen && self.clear(&water, false) => {
                n.min(9) + 1
            }
            StraightTicks::Previous(_) => 0,
        };
        let contour = matches!(self, Self::Contour { .. });
        let want = if contour && always {
            can_run
        } else {
            can_run
                && !pier_seen
                && !(contour && bypassing_pier)
                && (running || straight >= if contour { 5 } else { 3 })
                && self.clear(&water, running)
        };
        (straight, want)
    }
}
