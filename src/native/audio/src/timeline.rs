use crate::{Resampler, SAMPLE_RATE};
use std::num::NonZeroU32;

pub const BLOCK_SAMPLES: usize = 960;
const HZ: f64 = SAMPLE_RATE as f64;
const READ_LIMIT: f64 = 0.5;
const JITTER: f64 = 0.002;
const IDLE_GAP: f64 = 0.03;
const STEP_SPREAD: f64 = 0.0002;
const STEP_RUN: usize = 3;
const OUTLIER_RUN: usize = 25;

/// A complete 20 ms block before final clipping and NaN handling.
pub struct AudioBlock<'a> {
    /// Monotonic time of the first sample, in seconds.
    pub t: f64,
    /// First sample's 48 kHz position, including missing time.
    pub position: u64,
    pub samples: &'a [f64; BLOCK_SAMPLES],
    /// First block after opening a stream or losing audio.
    pub gap: bool,
}

/// Tracks device time across packets and source changes.
pub struct Timeline {
    rs: Resampler,
    clock: Clock,
    pending: Vec<f64>,
    restart: bool,
}

impl Timeline {
    pub fn new(rate: NonZeroU32) -> Self {
        Self {
            rs: Resampler::new(rate),
            clock: Clock::default(),
            pending: Vec::with_capacity(BLOCK_SAMPLES),
            restart: true,
        }
    }

    /// Reopen the source while retaining the previous block's time and position.
    pub fn begin_stream(&mut self, rate: NonZeroU32) {
        if self.rs.rate() != rate {
            self.rs = Resampler::new(rate);
        }
        self.restart = true;
    }

    /// QPC and receive time are seconds on the same monotonic clock.
    /// The callback borrows each finished block only for the duration of the call.
    pub fn push(
        &mut self,
        mono: &[f64],
        qpc: Option<f64>,
        discontinuity: bool,
        received: f64,
        mut emit: impl FnMut(AudioBlock<'_>),
    ) {
        let rate = self.rs.rate().get() as f64;
        let lead = self.rs.delay() / rate;
        let clock = &mut self.clock;
        let expected = clock.base + clock.frames as f64 / rate;
        let qpc = qpc.filter(|q| {
            (received - q).abs() <= READ_LIMIT
                || (clock.trusted && (q - expected).abs() <= IDLE_GAP)
        });
        let err = qpc.map(|q| q - expected);
        if self.restart || clock.needs_restart(err, received - expected, discontinuity, lead) {
            self.restart = false;
            self.rs.reset();
            self.pending.clear();
            clock.start_run(qpc, received, lead);
        }
        clock.frames += mono.len() as u64;
        self.pending.extend_from_slice(self.rs.process(mono));
        let (blocks, remainder) = self.pending.as_chunks::<BLOCK_SAMPLES>();
        for samples in blocks {
            emit(clock.block(samples, lead));
        }
        let left = remainder.len();
        let consumed = self.pending.len() - left;
        if consumed != 0 {
            self.pending.copy_within(consumed.., 0);
        }
        self.pending.truncate(left);
    }
}

#[derive(Default)]
struct Clock {
    base: f64, // smoothed time of input frame zero
    trusted: bool,
    delay: f64, // running minimum read delay
    frames: u64,
    emitted: u64,
    run_position: u64,
    ahead: f64, // seconds already credited before a backward clock correction
    outliers: Vec<f64>,
    last_t: Option<f64>,
    end_position: u64,
    end_t: f64,
}

impl Clock {
    fn needs_restart(
        &mut self,
        err: Option<f64>,
        late: f64,
        discontinuity: bool,
        lead: f64,
    ) -> bool {
        // Some drivers flag every packet. An on-time stamp overrides the hint.
        if discontinuity && !(self.trusted && err.is_some_and(|e| e.abs() <= JITTER)) {
            if self.emitted > 0 {
                return true;
            }
            self.trusted = false;
        }
        let Some(err) = err else {
            return late > READ_LIMIT;
        };
        if !self.trusted {
            if err.min(late) > IDLE_GAP {
                return true;
            }
            self.move_clock(err, lead);
            return false;
        }
        if err > IDLE_GAP {
            return true;
        }
        if err.abs() <= JITTER {
            self.base += 0.05 * err;
            self.delay = late.min(self.delay + 0.0001);
            self.outliers.clear();
            return false;
        }
        self.outliers.push(err);
        if spread(&self.outliers) > 2.0 * JITTER {
            self.outliers.clear();
            self.outliers.push(err);
        }
        let len = self.outliers.len();
        let step = if len >= STEP_RUN && spread(&self.outliers[len - STEP_RUN..]) <= STEP_SPREAD {
            &self.outliers[len - STEP_RUN..]
        } else if len >= OUTLIER_RUN {
            &self.outliers
        } else {
            return false;
        };
        // A lasting stamp step signals a short pause only if reads also shifted.
        if late - self.delay > err / 2.0 && err > 0.0 {
            return true;
        }
        self.move_clock(step.iter().sum::<f64>() / step.len() as f64, lead);
        false
    }

    fn move_clock(&mut self, by: f64, lead: f64) {
        self.base += by;
        self.delay -= by;
        self.trusted = true;
        self.outliers.clear();
        if self.emitted > 0 {
            self.ahead -= by;
        } else {
            self.place_run(lead);
        }
    }

    fn start_run(&mut self, qpc: Option<f64>, received: f64, lead: f64) {
        self.base = qpc.unwrap_or(received);
        self.trusted = qpc.is_some();
        self.delay = received - self.base;
        self.frames = 0;
        self.emitted = 0;
        self.outliers.clear();
        self.place_run(lead);
    }

    fn place_run(&mut self, lead: f64) {
        if self.last_t.is_some() {
            let missing = self.base - lead - self.end_t;
            self.run_position =
                self.end_position + (missing.max(0.0) * HZ).round_ties_even() as u64;
            self.ahead = (-missing).max(0.0);
        }
    }

    fn block<'a>(&mut self, samples: &'a [f64; BLOCK_SAMPLES], lead: f64) -> AudioBlock<'a> {
        let mut t = self.base + self.emitted as f64 / HZ - lead;
        let position = self.run_position + self.emitted;
        let gap = self.emitted == 0;
        self.emitted += BLOCK_SAMPLES as u64;
        self.end_position = position + BLOCK_SAMPLES as u64;
        // Preserve the corrected clock even when published times must be clamped.
        self.end_t = t + BLOCK_SAMPLES as f64 / HZ + self.ahead;
        if let Some(last) = self.last_t
            && t <= last
        {
            t = last.next_up();
        }
        self.last_t = Some(t);
        AudioBlock {
            t,
            position,
            samples,
            gap,
        }
    }
}

fn spread(values: &[f64]) -> f64 {
    let (min, max) = values.iter().fold((values[0], values[0]), |(lo, hi), &v| {
        (lo.min(v), hi.max(v))
    });
    max - min
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_drops_partial_audio_and_corrects_overlap() {
        let rate = NonZeroU32::new(SAMPLE_RATE).unwrap();
        let mut timeline = Timeline::new(rate);
        let mut events = Vec::new();
        for (t, n, level) in [(2.0, 1400, 0.5), (1.95, 960, 0.0), (2.1, 1920, 1.0)] {
            timeline.begin_stream(rate);
            timeline.push(&vec![level; n], Some(t), false, t + 0.01, |b| {
                assert!(b.samples.iter().all(|v| *v == level));
                events.push((b.t, b.position, b.gap));
            });
        }
        assert_eq!(
            events,
            [
                (2.0, 0, true),
                (2.0_f64.next_up(), 960, true),
                (2.1, 4800, true),
                (2.12, 5760, false)
            ]
        );
    }

    #[test]
    fn drift_and_spurious_flags_keep_the_same_run() {
        let mut timeline = Timeline::new(NonZeroU32::new(SAMPLE_RATE).unwrap());
        let mut count = 0;
        for i in 0..1000 {
            let t = 10.0 + i as f64 * 0.010001;
            timeline.push(&[0.0; 480], Some(t), true, t + 0.002, |b| {
                assert_eq!(b.gap, count == 0);
                assert_eq!(b.position, count * 960);
                assert!((b.t - (t - 0.010001)).abs() < 0.000021);
                count += 1;
            });
        }
        assert_eq!(count, 500);
    }
}
