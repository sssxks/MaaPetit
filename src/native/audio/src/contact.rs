//! Restore knock timestamps after the detector's lookahead. A discontinuity
//! can put two consecutive blocks on different parts of the capture clock.
use crate::{BLOCK_SAMPLES, KnockDetector, SAMPLE_RATE};
use std::{collections::VecDeque, num::NonZeroU32};

const SIGNAL_RMS: f64 = 1.0e-5;
const HISTORY: usize = 32;

struct Block {
    first: u64,
    end: u64,
    at: f64,
}

/// Evidence from one mono block. A missing signal must never be interpreted
/// as a long spell of audible game sound with no knock.
pub struct Contact<'a> {
    pub audible: bool,
    pub times: &'a [f64],
}

pub struct KnockStream {
    detector: KnockDetector,
    blocks: VecDeque<Block>,
    samples: Vec<f32>,
    indices: Vec<u64>,
    times: Vec<f64>,
}

impl Default for KnockStream {
    fn default() -> Self {
        Self {
            detector: KnockDetector::new(
                NonZeroU32::new(SAMPLE_RATE).expect("positive sample rate"),
            ),
            blocks: VecDeque::with_capacity(HISTORY),
            samples: Vec::with_capacity(BLOCK_SAMPLES),
            indices: Vec::new(),
            times: Vec::new(),
        }
    }
}

impl KnockStream {
    /// Input is 48 kHz mono. Both clocks are seconds on the same timeline.
    pub fn feed(&mut self, samples: &[f64], at: f64, received: f64) -> Contact<'_> {
        if samples.is_empty() {
            return Contact {
                audible: false,
                times: &[],
            };
        }
        self.samples.clear();
        let mut energy = 0.;
        self.samples.extend(samples.iter().map(|&v| {
            let v = if v.is_nan() { 0. } else { v.clamp(-1., 1.) };
            energy += v * v;
            v as f32
        }));
        let first = self.detector.total();
        if self.blocks.len() == HISTORY {
            self.blocks.pop_front();
        }
        self.blocks.push_back(Block {
            first,
            end: first + samples.len() as u64,
            at,
        });
        self.indices.clear();
        self.detector.feed(&self.samples, &mut self.indices);
        self.times.clear();
        self.times.extend(self.indices.iter().map(|&index| {
            self.blocks
                .iter()
                .rev()
                .find(|b| (b.first..b.end).contains(&index))
                .map_or(received, |b| {
                    b.at + (index - b.first) as f64 / f64::from(SAMPLE_RATE)
                })
        }));
        Contact {
            audible: (energy / samples.len() as f64).sqrt() >= SIGNAL_RMS,
            times: &self.times,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_survives_clipping_and_ignores_invalid_and_silent_samples() {
        let mut stream = KnockStream::default();
        assert!(!stream.feed(&[], 0., 0.).audible);
        assert!(!stream.feed(&[0., 1e-7, f64::NAN], 0., 0.).audible);
        assert!(stream.feed(&[2., -4., f64::NAN], 0., 0.).audible);
        assert!(stream.feed(&[1e-5], 0., 0.).audible);
        assert!(!stream.feed(&[9.99e-6], 0., 0.).audible);
    }

    #[test]
    fn a_knock_belongs_to_its_original_block_even_if_delivery_pauses() {
        let mut stream = KnockStream::default();
        let mut events = Vec::new();
        let mut seed = 743u32;
        for i in 0..90 {
            // A quiet background, so the synthetic burst does not end on
            // an otherwise perfectly silent baseline.
            let mut samples: [f64; BLOCK_SAMPLES] = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (f64::from(seed) / f64::from(u32::MAX) - 0.5) * 0.003
            });
            if (50..52).contains(&i) || (70..72).contains(&i) {
                for (j, v) in samples.iter_mut().enumerate() {
                    let t = (((i - 50) % 20) * BLOCK_SAMPLES + j) as f64 / f64::from(SAMPLE_RATE);
                    let first = (-t / 0.012).exp();
                    let second = if t >= 0.018 {
                        0.6 * (-(t - 0.018) / 0.012).exp()
                    } else {
                        0.
                    };
                    *v += (t * 3713. * std::f64::consts::TAU).sin() * (first + second) * 0.5;
                }
            }
            let at = 500. + i as f64 * 0.02 + if i >= 53 { 3. } else { 0. };
            events.extend_from_slice(stream.feed(&samples, at, at + 0.02).times);
        }
        assert_eq!(events.len(), 2, "{events:?}");
        assert!((events[1] - 504.4).abs() < 0.03, "{events:?}");
        assert!((events[0] - 501.).abs() < 0.08, "{events:?}");
        assert_eq!(stream.blocks.len(), HISTORY);
    }
}
