//! Track measured positions through camera shifts. A lead is never a measurement.
use super::{PondError, PondResponse};
use crate::pc::flick::norm;
use crate::{FlickDirection, FlickObservation, FlickTrial};

pub const POND_MAX_SPEED: f64 = 220.;
pub const POND_MAX_INTERVAL: f64 = 0.60;

// Equal prior mass per profile. A duration is uniform within each range.
pub const SWIM_SECONDS: [[f64; 2]; 3] = [
    [0.8 / 0.50, 1. / 0.33],
    [0.8 / 0.40, 1. / 0.20],
    [2. / 0.30, 4. / 0.30],
];
pub const REST_SECONDS: [[f64; 2]; 3] = [[2., 4.], [3., 6.], [2., 3.]];

fn nonzero(x: f64) -> Result<f64, PondError> {
    if x == 0. {
        Err(PondError::ZeroDivision)
    } else {
        Ok(x)
    }
}

/// Expected fraction of the next interval still in this state, given survival.
pub fn remaining_fraction(
    ranges: &[[f64; 2]],
    elapsed: f64,
    horizon: f64,
) -> Result<f64, PondError> {
    let (mut mass, mut travel) = (0., 0.);
    for &[low, high] in ranges {
        let start = low.max(elapsed);
        if start >= high {
            continue;
        }
        let width = nonzero(high - low)?;
        mass += (high - start) / width;
        let end = high.min(start.max(elapsed + horizon));
        travel += (high - end + (end - start) * ((start + end) / 2. - elapsed) / nonzero(horizon)?)
            / width;
    }
    // An overdue swim still has a measured velocity. A pause needs a restart.
    if mass == 0. {
        return Ok(if ranges == SWIM_SECONDS { 1. } else { 0. });
    }
    let fraction = travel / mass;
    Ok(if fraction.is_nan() {
        0.
    } else {
        fraction.clamp(0., 1.)
    })
}

#[derive(Clone, Debug, Default)]
pub struct PondMotion {
    pub last: Option<FlickObservation>,
    pub velocity: Option<[f64; 2]>,
    pub ahead: [f64; 2],
    pub swimming_s: f64,
    pub resting_s: f64,
    pub first_at: Option<f64>,
    pub first_feedback: Option<f64>,
    pub horizon: f64,
    pub pre_hold_velocity: Option<[f64; 2]>,
}

/// Frozen calibration and limits for a single camera frame.
pub struct PondFrame<'a> {
    pub trial: &'a FlickTrial,
    pub device: Option<&'a PondResponse>,
    pub pending_at: Option<f64>,
    pub size: [f64; 2],
    pub min_speed: f64,
    pub max_lead: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct PondStep {
    pub origin: [f64; 2],
    pub current: [f64; 2],
    pub dt: f64,
    pub patrol_velocity: Option<[f64; 2]>,
    pub opening: bool,
}

/// A moving sample that passed the interval and speed gates.
pub struct PondDisplacement {
    step: PondStep,
    old: Option<[f64; 2]>,
    distance: f64,
}

impl PondMotion {
    pub fn forecast_time(
        &mut self,
        device: Option<&PondResponse>,
        dt: f64,
        speed: f64,
        opening: bool,
    ) -> Result<f64, PondError> {
        let base = if opening {
            device.map_or(dt, |d| d.delay(dt))
        } else {
            dt
        };
        let span = if speed != 0. {
            let margin = device.map_or(0., PondResponse::margin);
            let extra = margin / speed;
            base + if extra < base { extra } else { base }
        } else {
            base
        };
        self.horizon = span * remaining_fraction(&SWIM_SECONDS, self.swimming_s, span)?;
        Ok(self.horizon)
    }

    /// A pre-zoom speed supplies evidence for one push only.
    pub fn carry(
        &mut self,
        device: Option<&PondResponse>,
        velocity: [f64; 2],
        swimming_s: f64,
        dt: f64,
        max_lead: f64,
    ) -> Result<(), PondError> {
        self.swimming_s = swimming_s + dt;
        let speed = norm(velocity);
        if speed == 0. {
            self.ahead = [0.; 2];
            return Ok(());
        }
        self.pre_hold_velocity = Some(velocity);
        let forecast = self.forecast_time(device, dt, speed, true)?;
        let cap = max_lead / speed;
        let horizon = if cap < forecast { cap } else { forecast };
        self.ahead = velocity.map(|v| v * horizon);
        Ok(())
    }

    /// Pass only hit/miss observations. Hosts with a custom lead cap can call
    /// track then advance separately to adjust the cap after association.
    pub fn observe(
        &mut self,
        frame: &PondFrame<'_>,
        obs: Option<FlickObservation>,
        shift: [f64; 2],
    ) -> Result<(), PondError> {
        if let Some(step) = self.track(obs, shift) {
            self.advance(frame, step)?;
        }
        Ok(())
    }

    pub fn track(&mut self, obs: Option<FlickObservation>, shift: [f64; 2]) -> Option<PondStep> {
        let prev = self.last;
        self.last = obs.filter(|o| o.association_valid && !o.red);
        let patrol_velocity = self.pre_hold_velocity.take();
        self.ahead = [0.; 2];
        if let (Some(a), Some(b)) = (prev, self.last)
            && a.track_epoch == b.track_epoch
            && a.frame_id.checked_add(1) == Some(b.frame_id)
        {
            return Some(PondStep {
                origin: [a.fish_xy[0] + shift[0], a.fish_xy[1] + shift[1]],
                current: b.fish_xy,
                dt: b.captured_at - a.captured_at,
                patrol_velocity,
                opening: false,
            });
        }
        self.velocity = None;
        self.swimming_s = 0.;
        self.resting_s = 0.;
        None
    }

    pub fn advance(&mut self, frame: &PondFrame<'_>, step: PondStep) -> Result<(), PondError> {
        if let Some(movement) = self.measure(step, frame.min_speed, frame.device, frame.pending_at)
        {
            self.project(
                movement,
                frame.trial,
                frame.size,
                frame.max_lead,
                frame.device,
            )?;
        }
        Ok(())
    }

    /// Hosts can defer loading the calibration until a moving sample survives.
    pub fn measure(
        &mut self,
        step: PondStep,
        min_speed: f64,
        device: Option<&PondResponse>,
        pending_at: Option<f64>,
    ) -> Option<PondDisplacement> {
        let PondStep {
            origin: [x0, y0],
            current: [x, y],
            dt,
            ..
        } = step;
        let old = self.velocity.take();
        self.ahead = [0.; 2];
        let (dx, dy) = (x - x0, y - y0);
        let mut limit = POND_MAX_INTERVAL;
        if let Some(device) = device
            && pending_at.is_some()
            && pending_at == self.first_at
        {
            // The first push includes packet splitting and camera settling.
            limit = limit.max(2. * device.delay(POND_MAX_INTERVAL));
        }
        let distance = norm([dx, dy]);
        if !(0.04..=limit).contains(&dt) || distance > POND_MAX_SPEED * dt {
            self.swimming_s = 0.;
            self.resting_s = 0.;
            return None;
        }
        if distance < min_speed * dt {
            self.resting_s += dt;
            self.swimming_s = 0.;
            return None;
        }

        Some(PondDisplacement {
            step,
            old,
            distance,
        })
    }

    pub fn project(
        &mut self,
        movement: PondDisplacement,
        trial: &FlickTrial,
        size: [f64; 2],
        max_lead: f64,
        device: Option<&PondResponse>,
    ) -> Result<(), PondError> {
        let PondDisplacement {
            step,
            old,
            distance,
        } = movement;
        let PondStep {
            origin: [x0, y0],
            current: [x, y],
            dt,
            patrol_velocity,
            opening,
        } = step;
        let (dx, dy) = (x - x0, y - y0);
        // Undo the midpoint response in center-screen pixels.
        let [width, height] = size;
        let [ax, ay] = &trial.frozen;
        let z = FlickTrial::plan_z(y0, y, nonzero(height)?);
        let use_y = trial.confidence(FlickDirection::Y, z) > 0;
        let coupling = if use_y && trial.confidence(FlickDirection::X, 0.) > 0 {
            ax.coupling()
        } else {
            0.
        };
        let shear = coupling * ((x0 + x) / (2. * nonzero(width)?) - 0.5);
        let center = if use_y { ay.predict(0.).0 } else { 1. };
        let vx = (dx - shear * dy) / dt;
        let vertical = if use_y {
            center / nonzero(ay.predict(z).0)?
        } else {
            1.
        };
        let vy = dy / dt * vertical;
        let old = patrol_velocity
            .map(|[px, py]| [px - shear * py, py * vertical])
            .or(old);
        self.velocity = Some([vx, vy]);
        // Keep only speed supported by both intervals along the new heading.
        let fraction = if let Some([px, py]) = old {
            let ratio = (px * vx + py * vy) / nonzero(vx * vx + vy * vy)?;
            if ratio.is_nan() {
                0.
            } else {
                ratio.clamp(0., 1.)
            }
        } else {
            1. - 0.5 * remaining_fraction(&REST_SECONDS, self.resting_s, dt)?
        };
        self.swimming_s = if fraction != 0. {
            self.swimming_s + dt
        } else {
            dt
        };
        self.resting_s = 0.;
        let horizon = fraction * self.forecast_time(device, dt, distance / dt, opening)?;
        let mut ly = vy * horizon;
        if use_y {
            ly *= ay.predict(FlickTrial::plan_z(y, y + ly, height)).0 / nonzero(center)?;
        }
        // Solve lx = vx*t + coupling*((x + lx/2)/width - .5)*ly.
        let denom = 1. - coupling * ly / (2. * width);
        if denom <= 0. {
            return Ok(());
        }
        let lx = (vx * horizon + coupling * (x / width - 0.5) * ly) / denom;
        let length = norm([lx, ly]);
        if length > 0. && length.is_finite() {
            let scale = 1_f64.min(max_lead / length);
            self.ahead = [lx * scale, ly * scale];
        }
        Ok(())
    }
}

#[test]
fn track_consumes_patrol_once_and_resets_on_loss() {
    let trial = FlickTrial::default();
    let device = PondResponse::default();
    let frame = PondFrame {
        trial: &trial,
        device: Some(&device),
        pending_at: Some(0.),
        size: [1280., 720.],
        min_speed: 26.,
        max_lead: 52.,
    };
    let mut motion = PondMotion {
        first_at: Some(0.),
        ..Default::default()
    };
    let mut obs = FlickObservation {
        frame_id: 1,
        track_epoch: 3,
        captured_at: 0.,
        reticle_xy: [500., 320.],
        fish_xy: [600., 320.],
        association_valid: true,
        red: false,
    };
    motion.observe(&frame, Some(obs), [0.; 2]).unwrap();
    motion
        .carry(Some(&device), [50., 0.], 0.2, 0.4, 52.)
        .unwrap();
    obs.frame_id += 1;
    obs.captured_at = 0.75;
    obs.fish_xy[0] -= 42.5;
    motion.observe(&frame, Some(obs), [-80., 0.]).unwrap();
    assert_eq!(motion.velocity, Some([50., 0.]));
    assert_eq!(motion.pre_hold_velocity, None);
    assert!(motion.ahead[0] > 0.);
    obs.track_epoch += 1;
    obs.frame_id += 1;
    motion.observe(&frame, Some(obs), [0.; 2]).unwrap();
    assert_eq!(motion.velocity, None);
    assert_eq!(motion.swimming_s, 0.);
    assert_eq!(motion.ahead, [0.; 2]);
}
