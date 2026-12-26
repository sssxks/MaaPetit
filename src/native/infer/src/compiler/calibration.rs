//! CPU-side calibration only. No reference convolutions or parser are linked
//! into runtime-only clients.
use super::reference::{Activation, Reference};
use crate::op::Op;
use crate::{Model, Session};

use anyhow::{Result, ensure};

#[derive(Default, Clone, Copy)]
pub(super) struct Range {
    pub min: f32,
    pub max: f32,
}
impl Range {
    fn observe(&mut self, data: &[f32]) -> bool {
        let mut low = self.min;
        let mut high = self.max;
        for &v in data {
            if !v.is_finite() {
                return false;
            }
            low = low.min(v);
            high = high.max(v);
        }
        self.min = low;
        self.max = high;
        true
    }
}

/// Positive pre-activation percentiles for the SiLU lookup. Positive float
/// bit patterns are ordered. Keep the exponent and seven mantissa bits
/// so outliers do not change the resolution of the other bins.
pub(super) struct Histogram {
    bins: Vec<u64>,
    count: u64,
}

impl Histogram {
    fn new() -> Self {
        Self {
            bins: vec![0; 0x8000],
            count: 0,
        }
    }

    fn observe(&mut self, data: &[f32]) {
        for &v in data {
            if v > 0. {
                self.bins[(v.to_bits() >> 16) as usize] += 1;
            }
        }
        self.count += data.len() as u64;
    }

    pub fn upper(&self, max: f32) -> f32 {
        // Preserve at least 99.99% of samples. With fewer than ten
        // thousand values keep the exact maximum.
        let mut left = self.count / 10_000;
        if left == 0 {
            return max;
        }
        for (i, &n) in self.bins.iter().enumerate().rev() {
            if n > left {
                return if i == 0 {
                    max
                } else {
                    max.min(f32::from_bits(((i + 1) as u32) << 16))
                };
            }
            left -= n;
        }
        max
    }
}

/// Collect activation ranges from unmodified model input tensors.
pub struct Calibrator {
    pub(super) session: Session,
    pub(super) ranges: Vec<Range>,
    pub(super) samples: usize,
    pub(super) tails: Vec<Option<Histogram>>,
}
impl Calibrator {
    pub fn new(onnx: &[u8]) -> Result<Self> {
        Ok(Self::from_model(super::lower::reference(&super::graph(
            onnx,
        )?)?))
    }

    /// The recognizer accepts real, variable-width crops without padding.
    pub fn recognizer(onnx: &[u8]) -> Result<Self> {
        Ok(Self::from_model(super::text::recognizer(onnx)?))
    }

    pub fn set_text_width(&mut self, width: usize) -> Result<()> {
        self.session.set_text_width(width)
    }

    /// Build the moving-scan variant of the repository's fish detector.
    pub fn fish_search(onnx: &[u8]) -> Result<Self> {
        let reference = super::lower::reference(&super::graph(onnx)?)?;
        Ok(Self::from_model(super::search::crop(reference)?))
    }

    fn from_model(reference: Model) -> Self {
        let ranges = vec![Range::default(); reference.steps()];
        let mut tails: Vec<_> = (0..reference.steps()).map(|_| None).collect();
        for s in &reference.steps {
            if let Op::Calibration(op) = &s.op
                && matches!(**op, Reference::Activate(Activation::Silu))
            {
                tails[s.inputs[0]] = Some(Histogram::new());
            }
        }
        Self {
            tails,
            session: Session::new(reference),
            ranges,
            samples: 0,
        }
    }
    pub fn model(&self) -> &Model {
        self.session.model()
    }
    pub fn samples(&self) -> usize {
        self.samples
    }
    pub fn observe(&mut self, frame: &[f32]) -> Result<&[f32]> {
        let input = self.session.input_mut();
        ensure!(
            input.len() == frame.len(),
            "expected {} values, got {}",
            input.len(),
            frame.len()
        );
        input.copy_from_slice(frame);
        ensure!(
            self.ranges[0].observe(input),
            "non-finite calibration input"
        );
        let mut i = 0;
        let mut invalid = None;
        let output = self.session.trace(|obs| {
            i += 1;
            let data = bytemuck::cast_slice(obs.bytes);
            if let Some(hist) = &mut self.tails[i] {
                hist.observe(data);
            }
            if !self.ranges[i].observe(data) && invalid.is_none() {
                invalid = Some(obs.name.to_owned());
            }
        });
        if let Some(name) = invalid {
            anyhow::bail!("non-finite activation at {name}");
        }
        self.samples += 1;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_uses_all_frames_and_preserves_small_samples() {
        let mut h = Histogram::new();
        h.observe(&[-0., 500.]);
        h.observe(&vec![-1.; 7998]);
        assert_eq!(h.upper(500.), 500.);
        h.observe(&vec![4.; 2000]);
        assert!((4. ..4.04).contains(&h.upper(500.)));
        h.observe(&[700.]);
        assert!((500. ..503.).contains(&h.upper(700.)));
    }
}
