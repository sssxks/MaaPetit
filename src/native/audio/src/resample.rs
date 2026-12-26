use std::{f64::consts::PI, num::NonZeroU32};

pub const SAMPLE_RATE: u32 = 48_000;

/// Continuous linear interpolation to 48 kHz with a Blackman-windowed
/// low-pass before decimation. All scratch buffers survive packet boundaries.
pub struct Resampler {
    rate: NonZeroU32,
    taps: Vec<f64>,
    history: Vec<f64>,
    filtered: Vec<f64>,
    output: Vec<f64>,
    last: f64,
    phase: f64,
}

impl Resampler {
    pub fn new(rate: NonZeroU32) -> Self {
        let taps = if rate.get() > SAMPLE_RATE {
            lowpass(rate.get() as f64)
        } else {
            Vec::new()
        };
        Self {
            rate,
            history: vec![0.0; taps.len().saturating_sub(1)],
            taps,
            filtered: Vec::new(),
            output: Vec::new(),
            last: 0.0,
            phase: 0.0,
        }
    }

    pub fn rate(&self) -> NonZeroU32 {
        self.rate
    }

    /// Input position of output sample j is j * step - delay, in frames.
    pub fn step(&self) -> f64 {
        self.rate.get() as f64 / SAMPLE_RATE as f64
    }
    pub fn delay(&self) -> f64 {
        (self.taps.len() / 2) as f64
    }

    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.last = 0.0;
        self.phase = 0.0;
    }

    pub fn process<'a>(&'a mut self, input: &'a [f64]) -> &'a [f64] {
        if self.rate.get() == SAMPLE_RATE || input.is_empty() {
            return input;
        }
        let step = self.step();
        let y = if self.taps.is_empty() {
            input
        } else {
            self.history.extend_from_slice(input);
            self.filtered.clear();
            self.filtered.extend(
                self.history
                    .windows(self.taps.len())
                    .map(|w| dot(w, &self.taps)),
            );
            self.history.copy_within(input.len().., 0);
            self.history.truncate(self.taps.len() - 1);
            &self.filtered
        };

        // Negative phase interpolates across the packet boundary.
        let n = y.len();
        let previous = std::mem::replace(&mut self.last, y[n - 1]);
        self.output.clear();
        if self.phase > (n - 1) as f64 {
            self.phase -= n as f64;
            return &self.output;
        }
        let count = (((n - 1) as f64 - self.phase) / step).floor() as usize + 1;
        self.output.extend((0..count).map(|j| {
            let u = self.phase + j as f64 * step + 1.0;
            let i = (u as usize).min(n - 1);
            let frac = u - i as f64;
            let left = if i == 0 { previous } else { y[i - 1] };
            left * (1.0 - frac) + y[i] * frac
        }));
        self.phase = self.phase + (count - 1) as f64 * step + step - n as f64;
        &self.output
    }
}

// Independent accumulators allow vectorization without fast-math.
fn dot(x: &[f64], taps: &[f64]) -> f64 {
    let (xs, tail) = x.as_chunks::<8>();
    let (ts, rest) = taps.as_chunks::<8>();
    let mut sums = [0.0; 8];
    for (a, b) in xs.iter().zip(ts) {
        for i in 0..8 {
            sums[i] += a[i] * b[i];
        }
    }
    sums.iter().sum::<f64>() + tail.iter().zip(rest).map(|(a, b)| a * b).sum::<f64>()
}

fn lowpass(rate: f64) -> Vec<f64> {
    let width = 2.0 * 20_000.0 / rate;
    let n = (5.5 * rate / 8_000.0).ceil() as usize | 1;
    let mut taps: Vec<_> = (0..n)
        .map(|i| {
            let m = i as f64 - (n / 2) as f64;
            let x = PI * (width * m);
            let sinc = if m == 0.0 { 1.0 } else { x.sin() / x };
            let angle = 2.0 * PI * m / (n - 1) as f64;
            width * sinc * (0.42 + 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos())
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    for t in &mut taps {
        *t /= sum;
    }
    taps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_frame_packets_preserve_phase_and_filter_history() {
        let input: Vec<_> = (0..5003).map(|i| (i as f64 * 0.2).sin()).collect();
        for rate in [8000, 44100, 48000, 88200, 96000, 192000] {
            let mut rs = Resampler::new(NonZeroU32::new(rate).unwrap());
            let expected = rs.process(&input).to_vec();
            rs.reset();
            let mut actual = Vec::new();
            for x in input.chunks(1) {
                actual.extend_from_slice(rs.process(x));
            }
            assert_eq!(actual.len(), expected.len(), "{rate}");
            for (a, b) in actual.iter().zip(expected) {
                assert!((a - b).abs() < 1e-10, "{rate}");
            }
        }
    }

    #[test]
    fn decimation_rejects_ultrasound_and_preserves_dc() {
        let mut rs = Resampler::new(NonZeroU32::new(96000).unwrap());
        let x: Vec<_> = (0..960)
            .map(|i| 0.3 + (i as f64 * PI * 0.625).sin())
            .collect();
        assert!(rs.process(&x)[40..].iter().all(|v| (v - 0.3).abs() < 1e-4));
    }
}
