use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex64};
use std::{collections::VecDeque, num::NonZeroU32, ops::Range, sync::Arc};

const BASELINE: usize = 200;

/// Streaming mono PCM detector. Positions are absolute sample offsets from the
/// first feed. A frame stays pending until its 80 ms lookahead is available.
pub struct KnockDetector {
    rate: f64,
    hop: usize,
    lookahead: usize,
    window: Vec<f32>,
    frame: Spectrum,
    shape: Option<Shape>,
    history: VecDeque<f32>,
    samples: VecDeque<f32>,
    ring_len: usize,
    max_chunk: usize,
    pending_start: u64,
    total: u64,
    last_event: Option<u64>,
}

impl KnockDetector {
    pub fn new(sample_rate: NonZeroU32) -> Self {
        let rate = f64::from(sample_rate.get());
        let rounded = |seconds: f64| (rate * seconds).round_ties_even() as usize;
        let hop = rounded(0.005).max(1);
        let win = rounded(0.010).max(2 * hop);
        let lookahead = rounded(0.080).max(1);
        let max_chunk = (4 * win).max((rate * 0.1) as usize);
        let ring_len = (2 * win).max(rounded(0.30));
        // At very low rates the pending frames may extend past the shape ring.
        let capacity = ring_len.max(max_chunk + win.max(win / 2 + lookahead));
        let window = (0..win)
            .map(|i| {
                let x = (2 * i) as f64 - (win - 1) as f64;
                (0.5 + 0.5 * (std::f64::consts::PI * x / (win - 1) as f64).cos()) as f32
            })
            .collect();
        Self {
            rate,
            hop,
            lookahead,
            window,
            frame: Spectrum::new(win, rate),
            shape: None,
            history: VecDeque::with_capacity(BASELINE),
            samples: VecDeque::with_capacity(capacity),
            ring_len,
            max_chunk,
            pending_start: 0,
            total: 0,
            last_event: None,
        }
    }

    pub fn window_len(&self) -> usize {
        self.window.len()
    }
    pub fn lookahead(&self) -> usize {
        self.lookahead
    }
    pub fn pending_start(&self) -> u64 {
        self.pending_start
    }
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Append accepted frame centres to the caller's event buffer.
    pub fn feed(&mut self, samples: &[f32], events: &mut Vec<u64>) {
        for chunk in samples.chunks(self.max_chunk) {
            let keep = self
                .ring_len
                .saturating_sub(chunk.len())
                .max((self.total - self.pending_start) as usize);
            self.samples
                .drain(..self.samples.len().saturating_sub(keep));
            self.samples.extend(chunk);
            self.total += chunk.len() as u64;
            let win = self.window.len();
            let required = win.max(win / 2 + self.lookahead);
            while self.total - self.pending_start >= required as u64 {
                let centre = self.pending_start + (win / 2) as u64;
                let start = self.samples.len() - (self.total - self.pending_start) as usize;
                for ((dst, sample), weight) in self
                    .frame
                    .time
                    .iter_mut()
                    .zip(self.samples.range(start..start + win))
                    .zip(&self.window)
                {
                    *dst = f64::from(sample * weight);
                }
                self.frame.transform();
                let (band, total) = self.frame.power();
                let energy = band.sqrt();
                if self.candidate(centre, band / (total + 1e-30), energy) && self.shape_ok(centre) {
                    self.last_event = Some(centre);
                    events.push(centre);
                }
                if self.history.len() == BASELINE {
                    self.history.pop_front();
                }
                self.history.push_back(energy as f32);
                self.pending_start += self.hop as u64;
            }
        }
    }

    fn candidate(&self, centre: u64, fraction: f64, energy: f64) -> bool {
        if self.history.len() < 12 || fraction < 0.30 {
            return false;
        }
        let mut buf = [0.0; BASELINE];
        let history = &mut buf[..self.history.len()];
        for (dst, value) in history.iter_mut().zip(&self.history) {
            *dst = *value;
        }
        let baseline = median(history);
        for value in history.iter_mut() {
            *value = (*value - baseline).abs();
        }
        let mad = f64::from(median(history)) + 1e-12;
        if (energy - f64::from(baseline)) / (1.4826 * mad) < 8.0 {
            return false;
        }
        let elapsed = self
            .last_event
            .map_or(centre + 1_000_000_000, |last| centre - last);
        elapsed as f64 / self.rate >= 0.06
    }

    fn shape_ok(&mut self, centre: u64) -> bool {
        let size = self.samples.len().min(self.ring_len);
        let age = (self.total - centre) as usize;
        if age > size || size < self.window.len() {
            return false;
        }
        // Unlike frame and hop lengths these offsets truncate toward zero.
        let pos = self.samples.len() - age;
        let lo = pos
            .saturating_sub((self.rate * 0.03) as usize)
            .max(self.samples.len() - size);
        let hi = self.samples.len().min(pos + (self.rate * 0.08) as usize);
        let len = hi - lo;
        let hop = ((self.rate * 0.001).round_ties_even() as usize).max(1);
        if len < (self.rate * 0.02) as usize || len / hop < 8 {
            return false;
        }
        if self
            .shape
            .as_ref()
            .is_none_or(|s| s.spectrum.time.len() != len)
        {
            self.shape = Some(Shape::new(len, self.rate));
        }
        let shape = self.shape.as_mut().unwrap();
        for (dst, sample) in shape
            .spectrum
            .time
            .iter_mut()
            .zip(self.samples.range(lo..hi))
        {
            *dst = f64::from(*sample);
        }
        shape.double_bounce(hop)
    }
}

fn median(values: &mut [f32]) -> f32 {
    if values.iter().any(|v| v.is_nan()) {
        return f32::NAN;
    }
    values.sort_unstable_by(f32::total_cmp);
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    }
}

struct Spectrum {
    forward: Arc<dyn RealToComplex<f64>>,
    time: Vec<f64>,
    bins: Vec<Complex64>,
    scratch: Vec<Complex64>,
    band: Range<usize>,
}

impl Spectrum {
    fn new(len: usize, rate: f64) -> Self {
        let forward = RealFftPlanner::new().plan_fft_forward(len);
        let bins = forward.make_output_vec();
        let step = 1.0 / (len as f64 * (1.0 / rate));
        let edge = |hz| {
            (0..bins.len())
                .find(|&i| i as f64 * step >= hz)
                .unwrap_or(bins.len())
        };
        let band = edge(2500.0)..edge(6000.0);
        Self {
            time: forward.make_input_vec(),
            scratch: forward.make_scratch_vec(),
            forward,
            bins,
            band,
        }
    }

    fn transform(&mut self) {
        self.forward
            .process_with_scratch(&mut self.time, &mut self.bins, &mut self.scratch)
            .expect("buffers sized by FFT plan");
    }

    fn power(&self) -> (f64, f64) {
        let mut band = 0.0;
        let mut total = 0.0;
        for (i, bin) in self.bins.iter().enumerate() {
            let power = bin.norm().powi(2);
            total += power;
            if self.band.contains(&i) {
                band += power;
            }
        }
        (band, total)
    }
}

struct Shape {
    spectrum: Spectrum,
    inverse: Arc<dyn ComplexToReal<f64>>,
    envelope: Vec<f64>,
}

impl Shape {
    fn new(len: usize, rate: f64) -> Self {
        let mut spectrum = Spectrum::new(len, rate);
        let inverse = RealFftPlanner::new().plan_fft_inverse(len);
        let scratch = &mut spectrum.scratch;
        scratch.resize(
            scratch.len().max(inverse.get_scratch_len()),
            Complex64::default(),
        );
        Self {
            spectrum,
            inverse,
            envelope: Vec::new(),
        }
    }

    fn double_bounce(&mut self, hop: usize) -> bool {
        let s = &mut self.spectrum;
        s.transform();
        s.bins[..s.band.start].fill(Complex64::default());
        s.bins[s.band.end..].fill(Complex64::default());
        if s.bins.iter().any(|b| !b.is_finite()) {
            return false;
        }
        let scale = 1.0 / s.time.len() as f64;
        self.inverse
            .process_with_scratch(&mut s.bins, &mut s.time, &mut s.scratch)
            .expect("real spectrum with matching inverse buffers");
        let env = &mut self.envelope;
        env.clear();
        let mut peak = 0.0;
        let mut index = 0;
        for frame in s.time.chunks_exact(hop) {
            let rms = (frame.iter().map(|x| (x * scale).powi(2)).sum::<f64>() / hop as f64).sqrt();
            if rms > peak {
                peak = rms;
                index = env.len();
            }
            env.push(rms);
        }
        let after = &env[index..];
        if peak <= 0.0 || after.iter().filter(|&&v| v > 0.2 * peak).count() < 8 {
            return false;
        }
        after[3..after.len().min(26)]
            .iter()
            .any(|v| v / peak >= 0.40)
    }
}
