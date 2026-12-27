//! Acoustic contact candidates for 48 kHz game playback. The desktop
//! silence gate detects many short sounds, including the entry splash.
//! For first contact we also need the rapid upward pitch sweep.
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex32};
use std::sync::Arc;

const WINDOW: usize = 480;
const HOP: usize = 96;
const HISTORY: usize = 17;

#[derive(Clone, Copy, Default)]
struct Band {
    power: f32,
    bin: usize,
    focus: f32,
    tail_focus: f32,
}

impl Band {
    fn measure(spectrum: &[Complex32]) -> Self {
        // Each bin spans 100 Hz. Keep the peak and its immediate neighbors
        // together so a tone between bins has the same interpretation.
        let power = |band: &[Complex32]| band.iter().map(Complex32::norm_sqr).sum::<f32>();
        let mut bin = 22;
        for i in 23..44 {
            if spectrum[i].norm_sqr() > spectrum[bin].norm_sqr() {
                bin = i;
            }
        }
        let peak = power(&spectrum[bin - 1..=bin + 1]);
        let band = power(&spectrum[22..44]);
        let high = band + power(&spectrum[44..100]) + 1e-20;
        Self {
            power: band,
            bin,
            focus: peak / (high + power(&spectrum[17..22])),
            tail_focus: peak / high,
        }
    }
}

/// Absolute sample positions refer to the peak before lookahead. Feed
/// consecutive normalized mono blocks, regardless of the recorder's buffer size.
pub struct CoastalKnocks {
    fft: Arc<dyn RealToComplex<f32>>,
    window: [f32; WINDOW],
    ring: [f32; WINDOW],
    filled: usize,
    samples: [f32; WINDOW],
    bins: Vec<Complex32>,
    scratch: Vec<Complex32>,
    history: [Band; HISTORY],
    total: u64,
    next: u64,
}

impl Default for CoastalKnocks {
    fn default() -> Self {
        let fft = RealFftPlanner::new().plan_fft_forward(WINDOW);
        Self {
            bins: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window: std::array::from_fn(|i| {
                let phase = std::f32::consts::TAU * i as f32 / (WINDOW - 1) as f32;
                0.5 - 0.5 * phase.cos()
            }),
            ring: [0.; WINDOW],
            samples: [0.; WINDOW],
            filled: 0,
            history: [Band::default(); HISTORY],
            total: 0,
            next: 0,
        }
    }
}

impl CoastalKnocks {
    pub fn feed(&mut self, mono: impl IntoIterator<Item = f32>, mut on_hit: impl FnMut(u64)) {
        for sample in mono {
            self.ring[self.filled] = sample;
            self.filled += 1;
            self.total += 1;
            if self.filled == WINDOW {
                self.analyze(&mut on_hit);
                self.ring.copy_within(HOP.., 0);
                self.filled -= HOP;
            }
        }
    }

    fn analyze(&mut self, on_hit: &mut impl FnMut(u64)) {
        for (i, sample) in self.samples.iter_mut().enumerate() {
            *sample = self.ring[i] * self.window[i];
        }
        self.fft
            .process_with_scratch(&mut self.samples, &mut self.bins, &mut self.scratch)
            .expect("buffers sized by the FFT plan");
        self.history.rotate_left(1);
        self.history[HISTORY - 1] = Band::measure(&self.bins);
        if self.total < (WINDOW + (HISTORY - 1) * HOP) as u64 {
            return;
        }
        let at = self.total - (WINDOW / 2 + 12 * HOP) as u64;
        if at >= self.next && contact(&self.history) {
            self.next = at + 60 * 48;
            on_hit(at);
        }
    }
}

fn contact(history: &[Band; HISTORY]) -> bool {
    // A short, concentrated 2.4–3.6 kHz peak rises by 200–600 Hz
    // while it decays. Compare relative energy at -8, +8 and +24 ms.
    // The broad entry splash and the sustained tones of the walking HUD
    // have different envelopes even at the same playback volume.
    let peak = history[4];
    let tail = history[8];
    peak.power > 1e-6
        && peak.power > history[3].power
        && peak.power >= history[5].power
        && (24..=36).contains(&peak.bin)
        && peak.focus >= 0.34
        && (peak.bin + 2..=peak.bin + 6).contains(&tail.bin)
        && tail.tail_focus >= 0.40
        && history[0].power <= 0.11 * peak.power
        && (0.12 * peak.power..=0.60 * peak.power).contains(&tail.power)
        && history[16].power <= 0.10 * peak.power
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pulse(slope: f32, gain: f32) -> Vec<f32> {
        (0..4800)
            .map(|i| {
                let t = (i as f32 - 1920.) / 48000.;
                if t < 0. {
                    return 0.;
                }
                let phase = std::f32::consts::TAU * t * (2460. + 0.5 * slope * t);
                gain * phase.sin() * (-90. * t).exp()
            })
            .collect()
    }

    fn detect(input: &[f32], chunk: usize) -> Vec<u64> {
        let mut detector = CoastalKnocks::default();
        let mut hits = Vec::new();
        for block in input.chunks(chunk) {
            detector.feed(block.iter().copied(), |at| hits.push(at));
        }
        hits
    }

    #[test]
    fn a_rising_contact_is_timed_at_the_peak_across_capture_boundaries() {
        let sound = pulse(38000., 0.08);
        let hits = detect(&sound, 960);
        assert_eq!(hits.len(), 1);
        assert!((1920..=2400).contains(&hits[0]));
        assert_eq!(detect(&sound, 73), hits);
        assert_eq!(detect(&pulse(38000., 0.002), 721), hits);
    }

    #[test]
    fn a_flat_or_falling_tone_and_silence_are_not_contacts() {
        assert!(detect(&pulse(-28000., 0.7), 960).is_empty());
        assert!(detect(&pulse(0., 0.7), 960).is_empty());
        assert!(detect(&[0.; 4800], 960).is_empty());
    }
}
