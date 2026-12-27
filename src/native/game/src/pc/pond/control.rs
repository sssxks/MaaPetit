//! Translate pond intercepts to mouse packets and measure their response.
//! The world motion is measured from the ring after camera compensation.
//! Fish coordinates establish identity but never calibrate mouse sensitivity.
use super::{PondError, PondResponse};
use crate::pc::flick::{
    FlickDirection::{X, Y},
    FlickMotion, FlickObservation, FlickTrial, norm,
};

pub struct PondControl<'a> {
    pub trial: &'a FlickTrial,
    pub width: f64,
    pub vertical: f64,
    pub z: f64,
}

pub struct PondFeedback {
    pub offset: [f64; 2],
    pub packet: f64,
    pub travel: [Option<f64>; 2],
}

fn packets([x, y]: [f64; 2]) -> f64 {
    (x.abs() / 460.).ceil().max((y.abs() / 260.).ceil()).max(1.)
}

pub fn pond_packet_size(sent: [i64; 2]) -> f64 {
    let delta = sent.map(|u| u as f64);
    norm(delta) / packets(delta)
}

impl PondControl<'_> {
    fn shear(&self, from: f64, to: f64, dy: i64) -> f64 {
        self.trial.frozen[0].coupling()
            * self
                .trial
                .perspective(from, to, dy, self.vertical, self.width, self.z)
    }

    /// The aim point already includes the lead. Preserve its direction when
    /// the remaining time only allows a fraction of the desired displacement.
    pub fn sweep(
        &self,
        [u, v]: [f64; 2],
        [x, y]: [f64; 2],
        [gx, gy]: [f64; 2],
        budget: i32,
        device: Option<&PondResponse>,
    ) -> Result<[i64; 2], PondError> {
        if budget <= 0 || self.vertical == 0. || self.width == 0. {
            return Err(PondError::ZeroDivision);
        }
        let (ex, ey) = (x - u, y - v);
        let round = |v: f64| {
            if v.is_nan() {
                Err(PondError::NanCommand)
            } else if !v.is_finite() {
                Err(PondError::InfiniteCommand)
            } else {
                Ok(v.round_ties_even() as i64)
            }
        };
        if let Some(device) = device {
            // Estimate vertical travel at the frozen gain. Acceleration can
            // change the mouse counts required for the same camera shear.
            let base = self.trial.gain(Y, self.z);
            let shape = base * self.trial.frozen[1].predict(0.).0 / self.vertical;
            if shape == 0. {
                return Err(PondError::ZeroDivision);
            }
            let passive = self.shear(u, x, round(ey * base / self.vertical)?);
            if let Some(sent) =
                device.command([ex - passive, ey * shape], [gx, gy / shape], budget)?
            {
                return Ok(sent);
            }
        }
        let dy = round(ey * gy)?;
        let dx = round((ex - self.shear(u, x, dy)) * gx)?;
        let scale = (dx.unsigned_abs() as f64 / (460. * budget as f64))
            .max(dy.unsigned_abs() as f64 / (260. * budget as f64))
            .max(1.);
        Ok([round(dx as f64 / scale)?, round(dy as f64 / scale)?])
    }

    pub fn feedback(
        &self,
        input: &FlickMotion,
        after: &FlickObservation,
        [sx, sy]: [f64; 2],
    ) -> Option<PondFeedback> {
        let before = &input.before;
        if input.retry
            || input.probing
            || after.captured_at <= before.captured_at
            || !before.association_valid
            || !after.association_valid
            || before.track_epoch != after.track_epoch
            || before.frame_id.checked_add(1) != Some(after.frame_id)
            || before.red
            || after.red
            || input.frame_h == 0.
            || self.width == 0.
            || self.vertical == 0.
        {
            return None;
        }
        let [u, v] = before.reticle_xy;
        let [x, y] = after.reticle_xy;
        let [dx, dy] = [x - u - sx, y - v - sy];
        let mut travel = [None, None];
        if self.trial.confidence(X, self.z) > 0 {
            let shear = self.trial.frozen[0].coupling() * ((u + dx * 0.5) / self.width - 0.5);
            travel[0] = Some(dx - shear * dy);
        }
        if self.trial.confidence(Y, self.z) > 0 {
            let axis = self.trial.frozen[1];
            let z = FlickTrial::plan_z(v, v + dy, input.frame_h);
            travel[1] = Some(dy / self.vertical * axis.predict(0.).0 / axis.predict(z).0);
        }
        Some(PondFeedback {
            offset: [x - after.fish_xy[0], y - after.fish_xy[1]],
            packet: pond_packet_size(input.sent),
            travel,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_direction_at_packet_limits_and_use_the_resulting_packet_size() {
        let trial = FlickTrial::default();
        let control = PondControl {
            trial: &trial,
            width: 1280.,
            vertical: 1.,
            z: 0.,
        };
        let start = [600., 230.];
        let end = [700., 430.];
        assert_eq!(
            control.sweep(start, end, [3., 4.], 1, None).unwrap(),
            [98, 260]
        );
        assert_eq!(pond_packet_size([0, 960]), 240.);
        let mut device = PondResponse::default();
        for (packet, gain) in [(100, 6.), (100, 6.), (300, 3.), (300, 3.)] {
            device.observe_axis(X, packet as f64, packet, packet as f64 / gain);
        }
        assert_eq!(
            control
                .sweep(
                    start,
                    [600. + 200. / 4.5, 230.],
                    [6., 6.],
                    16,
                    Some(&device)
                )
                .unwrap(),
            [200, 0]
        );
    }
}
