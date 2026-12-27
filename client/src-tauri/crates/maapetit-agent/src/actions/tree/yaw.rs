//! Visual fourfold yaw feedback. Straight edges repeat after a quarter turn.
use super::{Host, Result};

#[derive(Default)]
pub(super) struct Yaw {
    samples: Vec<f64>,
}

pub(super) fn top(h: &impl Host, n: u32, dy: i32) -> Result {
    for _ in 0..n {
        h.turn(0, dy)?;
        h.wait(0.03)?;
    }
    h.wait(0.08)
}
pub(super) fn drag(h: &impl Host, mut dx: i32) -> Result {
    while dx != 0 {
        let d = dx.clamp(-260, 260);
        h.turn(d, 0)?;
        dx -= d;
        h.wait(0.055)?;
    }
    h.wait(0.18)
}
pub(super) fn delta(prev: f64, skew: f64, dx: i32) -> f64 {
    let sign = f64::from(dx.signum());
    sign * ((sign * (prev - skew) + 15.).rem_euclid(90.) - 15.)
}
fn minimum(scale: Option<f64>) -> i32 {
    scale.map_or(12, |s| s.round_ties_even().clamp(6., 16.) as i32)
}

impl Yaw {
    pub(super) fn scale(&self) -> Option<f64> {
        if self.samples.is_empty() {
            return None;
        }
        let mut a = [0.; 8];
        let n = self.samples.len();
        a[..n].copy_from_slice(&self.samples);
        a[..n].sort_unstable_by(f64::total_cmp);
        Some((a[n / 2] + a[(n - 1) / 2]) * 0.5)
    }
    pub(super) fn record(&mut self, dx: i32, step: f64) {
        if dx.abs() < 32 || step.abs() < 3.5 {
            return;
        }
        let sample = dx as f64 / step;
        if !(1.0..=80.).contains(&sample) {
            return;
        }
        if step.abs() >= 10.
            && self
                .scale()
                .is_some_and(|s| sample > s * 1.45 || sample < s / 1.45)
        {
            self.samples.clear();
        }
        if self.samples.len() == 8 {
            self.samples.remove(0);
        }
        self.samples.push(sample)
    }
    pub(super) fn align<H: Host>(
        &mut self,
        h: &H,
        iterations: u32,
        mut measure: impl FnMut(&H::Frame) -> Option<f64>,
    ) -> Result {
        let (mut last, mut local) = (None, None);
        for _ in 0..iterations {
            h.check()?;
            let Some(skew) = h.capture().as_ref().and_then(&mut measure) else {
                return Ok(());
            };
            if let Some((prev, dx)) = last {
                let step = delta(prev, skew, dx);
                self.record(dx, step);
                let estimate = dx as f64 / step;
                if self.scale().is_none() && step.abs() >= 1.5 && (1.0..=80.).contains(&estimate) {
                    local = Some(estimate);
                }
            }
            if skew.abs() <= 2.5 {
                return Ok(());
            }
            let scale = self.scale().or(local);
            let dx = scale.map_or_else(
                || (skew * 8.).clamp(-80., 80.),
                |s| (skew * 0.8).clamp(-35., 35.) * s,
            );
            let min = minimum(scale);
            let dx = skew.signum() as i32 * (dx.round_ties_even().abs() as i32).max(min);
            drag(h, dx)?;
            last = Some((skew, dx));
        }
        top(h, 2, 160)?;
        h.wait(0.08)?;
        if let Some(f) = h.capture() {
            measure(&f);
        }
        Ok(())
    }
    pub(super) fn quarter<H: Host>(
        &mut self,
        h: &H,
        k: i32,
        mut measure: impl FnMut(&H::Frame) -> Option<f64>,
    ) -> Result {
        let target = f64::from(k.clamp(-2, 2)) * 90.;
        if let Some(start) = h.capture().as_ref().and_then(&mut measure) {
            let (mut yaw, mut prev) = (-start, start);
            let (mut probe, mut acc, mut degrees) = (80, 0, 0.);
            let (mut total, mut skipped, mut misses, mut stalls) = (0, 0, 0, 0);
            for _ in 0..18 {
                let left = target - yaw;
                if left.abs() <= 2.5 && skipped == 0 {
                    if (yaw + start).abs() >= 45. {
                        self.record(total, yaw + start);
                    }
                    break;
                }
                let sign = if left >= 0. { 1 } else { -1 };
                let scale = self.scale();
                let dx = if skipped != 0 {
                    sign * scale.map_or(80, |s| (12. * s).round_ties_even().clamp(16., 260.) as i32)
                } else if let Some(s) = scale {
                    let mag = if left.abs() > 35. {
                        35.
                    } else if left.abs() <= 15. {
                        left.abs() * 0.85
                    } else {
                        left.abs() * 0.92
                    };
                    sign * ((mag * s).round_ties_even() as i32).max(minimum(scale))
                } else {
                    sign * probe
                };
                drag(h, dx)?;
                total += dx;
                let Some(f) = h.capture() else { break };
                let Some(skew) = measure(&f) else {
                    misses += 1;
                    skipped += dx;
                    if misses >= 3 {
                        let s = scale.unwrap_or(17.2);
                        yaw += skipped as f64 / s;
                        if (target - yaw).abs() > 2.5 {
                            drag(h, ((target - yaw) * s).round_ties_even() as i32)?;
                        }
                        break;
                    }
                    continue;
                };
                misses = 0;
                let actual = dx + skipped;
                skipped = 0;
                let step = if let Some(s) =
                    scale.filter(|s| actual != dx && actual.abs() as f64 / s >= 60.)
                {
                    let d = actual as f64 / s;
                    yaw += d;
                    yaw += (-skew - yaw + 45.).rem_euclid(90.) - 45.;
                    d
                } else {
                    let d = delta(prev, skew, actual);
                    self.record(actual, d);
                    if self.samples.is_empty() && actual as f64 * d > 0. {
                        acc += actual.abs();
                        degrees += d.abs();
                        if degrees >= 3.5 {
                            self.record(acc, degrees);
                        } else if d.abs() < 4.5 {
                            probe = ((probe as f64 * 2.2).round_ties_even() as i32).min(260);
                        }
                    }
                    yaw += d;
                    d
                };
                prev = skew;
                stalls = if step.abs() < 0.8 { stalls + 1 } else { 0 };
                if stalls >= 3 {
                    break;
                }
            }
        } else {
            drag(
                h,
                (target * self.scale().unwrap_or(17.2)).round_ties_even() as i32,
            )?;
        }
        top(h, 2, 160)?;
        self.align(h, 6, measure)
    }
}

#[test]
fn yaw_wrap_and_dpi_change() {
    assert_eq!(delta(-40., 38., 120), 12.);
    assert_eq!(delta(44., -41., -60), -5.);
    let mut y = Yaw::default();
    y.record(180, 10.);
    y.record(160, 10.);
    assert_eq!(y.scale(), Some(17.));
    y.record(120, 15.);
    assert_eq!(y.scale(), Some(8.));
}

pub(super) fn edges(line: &[u8], soil: &[u8]) -> Option<f64> {
    use super::{
        mask::{self, SIZE, W},
        model::hud,
    };
    if line.iter().filter(|&&v| v != 0).count() < 250 {
        return None;
    }
    // Per-row distance to line, then probe the horizontal chord of each disk row.
    let mut near = vec![0; SIZE];
    for (src, row) in line.chunks_exact(W).zip(near.chunks_exact_mut(W)) {
        let mut d = 255u8;
        for (x, &v) in src.iter().enumerate() {
            d = if v != 0 { 0 } else { d.saturating_add(1) };
            row[x] = d;
        }
        d = 255;
        for x in (0..W).rev() {
            d = if src[x] != 0 { 0 } else { d.saturating_add(1) };
            row[x] = row[x].min(d);
        }
    }
    let chord: [u8; 46] = std::array::from_fn(|i| ((45 * 45 - i * i) as f64).sqrt().round() as u8);
    let mut road = vec![0f32; SIZE];
    for i in 0..SIZE {
        if line[i] > 0
            || soil[i] > 0
                && chord.iter().enumerate().any(|(dy, &r)| {
                    i >= dy * W && near[i - dy * W] <= r
                        || i + dy * W < SIZE && near[i + dy * W] <= r
                })
        {
            road[i] = 255.;
        }
    }
    let mut ignore: Vec<_> = (0..SIZE)
        .map(|i| u8::from(hud(i % W, i / W) || mask::player(i % W, i / W)))
        .collect();
    mask::morph(&mut ignore, &mut vec![0; SIZE], 7, 7, true);
    let coeff: [f32; 25] = std::array::from_fn(|k| (-((k as f32 - 12.).powi(2)) / 18.).exp());
    let total = coeff.iter().sum::<f32>();
    let mut tmp = vec![0.; SIZE];
    for stride in [1, W] {
        tmp.fill(0.);
        let len = if stride == 1 { W } else { SIZE };
        for (a, b) in road.chunks_exact(len).zip(tmp.chunks_exact_mut(len)) {
            for (k, &weight) in coeff.iter().enumerate() {
                let src = k.saturating_sub(12) * stride;
                let dst = 12usize.saturating_sub(k) * stride;
                for (out, &pixel) in b[dst..].iter_mut().zip(&a[src..]) {
                    *out += pixel * (weight / total);
                }
            }
        }
        std::mem::swap(&mut tmp, &mut road);
    }
    let mut flat = vec![0.; W * 960];
    for y in 0..960 {
        let sy = ((y as f32 + 0.5) * 0.75 - 0.5).clamp(0., 719.);
        let i = sy as usize;
        let d = sy.fract();
        for x in 0..W {
            flat[y * W + x] = road[i * W + x] * (1. - d) + road[(i + 1).min(719) * W + x] * d;
        }
    }
    let mut gradients = Vec::new();
    let mut peak = 0f32;
    for y in 1..959 {
        for x in 1..W - 1 {
            if ignore[(y * 3 / 4) * W + x] != 0 {
                continue;
            }
            let i = y * W + x;
            let grad = |a, b| {
                flat[i + a + b] - flat[i - a + b]
                    + 2. * (flat[i + a] - flat[i - a])
                    + flat[i + a - b]
                    - flat[i - a - b]
            };
            let (gx, gy) = (grad(1usize, W), grad(W, 1));
            let mag = (gx * gx + gy * gy).sqrt();
            if mag > 0. {
                gradients.push((gx, gy, mag));
                peak = peak.max(mag);
            }
        }
    }
    let (mut n, mut c, mut s, mut weight) = (0, 0., 0., 0.);
    for (x, y, m) in gradients {
        if m <= 0.1 * peak {
            continue;
        }
        let (sin, cos) = (4. * f64::from(y).atan2(f64::from(x))).sin_cos();
        n += 1;
        c += cos * f64::from(m);
        s += sin * f64::from(m);
        weight += f64::from(m);
    }
    (n >= 200 && c.hypot(s) >= 0.35 * weight).then(|| s.atan2(c).to_degrees() * 0.25)
}
