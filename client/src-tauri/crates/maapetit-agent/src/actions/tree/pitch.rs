//! Fixed-step calibration. The desktop camera tracker reports 720p screen translation.
use super::{desktop::Desktop, Host, Result};
use petit_game::AimCamera;

fn step(h: &Desktop<'_>, camera: &mut AimCamera, dy: i32) -> Result<Option<f64>> {
    h.turn(0, dy)?;
    h.wait(0.055)?;
    Ok(h.capture().map(|f| camera.observe(f.bgr())[1]))
}

fn sweep(h: &Desktop<'_>, camera: &mut AimCamera, dy: i32) -> Result<Option<Vec<f64>>> {
    let mut samples = Vec::with_capacity(60);
    for _ in 0..60 {
        let Some(y) = step(h, camera, dy)? else {
            return Ok(None);
        };
        samples.push(y);
        if samples.ends_with(&[0., 0.])
            || samples.len() >= 2 && samples.iter().rev().take(2).all(|v| v.abs() <= 2.)
        {
            while samples.last().is_some_and(|v| v.abs() <= 2.) {
                samples.pop();
            }
            return Ok(Some(samples));
        }
    }
    Ok(None)
}

fn span(samples: &[f64]) -> Option<f64> {
    let [.., prev, last] = samples else {
        return None;
    };
    let fraction = if prev.abs() > 6. && last.abs() < prev.abs() * 0.90 {
        (last / prev).abs().clamp(0.10, 1.)
    } else {
        1.
    };
    Some((samples.len() - 1) as f64 + fraction)
}

impl Desktop<'_> {
    fn calibrate(&self, u: f64) -> Result<bool> {
        let mut camera = AimCamera::default();
        let Some(f) = self.capture() else {
            return Ok(false);
        };
        camera.observe(f.bgr());
        let mut dy = 120;
        let Some(down) = sweep(self, &mut camera, dy)? else {
            return Ok(false);
        };
        let mut peak = down.into_iter().map(f64::abs).fold(0., f64::max);
        if peak < 2.5 {
            let Some(probe) = step(self, &mut camera, -dy)? else {
                return Ok(false);
            };
            peak = probe.abs();
            if sweep(self, &mut camera, dy)?.is_none() {
                return Ok(false);
            }
        }
        if peak > 75. {
            dy = (120. * 34. / peak).round_ties_even().clamp(16., 220.) as i32;
        }
        let Some(mut samples) = sweep(self, &mut camera, -dy)? else {
            return Ok(false);
        };
        let inverted = samples.iter().sum::<f64>() <= -35.
            && samples.iter().filter(|&&v| v < -2.).count()
                > samples.iter().filter(|&&v| v > 2.).count();
        let count = samples.iter().filter(|v| v.abs() > 2.).count();
        let old = dy;
        if !(6..=28).contains(&count) {
            dy = (f64::from(dy) * count.max(1) as f64 / 14.)
                .round_ties_even()
                .clamp(16., 220.) as i32;
        }
        if inverted {
            dy = -dy;
        }
        if old != dy {
            if !inverted && sweep(self, &mut camera, dy)?.is_none() {
                return Ok(false);
            }
            let Some(full) = sweep(self, &mut camera, -dy)? else {
                return Ok(false);
            };
            samples = full;
        }
        let Some(full) = span(&samples) else {
            return Ok(false);
        };
        if full < 1.5 || sweep(self, &mut camera, dy)?.is_none() {
            return Ok(false);
        }
        let target = u * full;
        let whole = (target + 1e-6).floor();
        let tail = ((target - whole) * f64::from(dy)).round_ties_even() as i32;
        let mut still = false;
        for amount in
            std::iter::repeat_n(dy, whole as usize).chain((tail.abs() >= 6).then_some(tail))
        {
            let Some(y) = step(self, &mut camera, -amount)? else {
                return Ok(false);
            };
            if still && y.abs() <= 2. {
                return Ok(false);
            }
            still = y.abs() <= 2.;
        }
        self.log(&format!(
            "已锁定低俯角（目标 {u:.2}，步幅 {dy}，全行程 {full:.1} 步）。"
        ));
        Ok(true)
    }

    pub(super) fn lock_pitch(&self, u: f64) -> Result {
        if u <= 0. || self.calibrate(u)? {
            return Ok(());
        }
        self.log(&format!(
            "跨设备俯仰标定未收敛，回退按比例开环抬头（u={u:.2}）。"
        ));
        for _ in 0..8 {
            self.turn(0, 200)?;
            self.wait(0.03)?;
        }
        self.wait(0.08)?;
        let mut remaining = (u * 1680.).round_ties_even() as i32;
        while remaining > 0 {
            let tick = remaining.min(240);
            self.turn(0, -tick)?;
            remaining -= tick;
            self.wait(0.045)?;
        }
        self.wait(0.14)
    }
}
