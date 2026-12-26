//! CPU-side calibration only. No reference convolutions or parser are linked
//! into runtime-only clients.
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

/// Collect activation ranges from unmodified model input tensors.
pub struct Calibrator {
    pub(super) session: Session,
    pub(super) ranges: Vec<Range>,
    pub(super) samples: usize,
}
impl Calibrator {
    pub fn new(onnx: &[u8]) -> Result<Self> {
        let reference = super::lower::reference(&super::graph(onnx)?)?;
        let ranges = vec![Range::default(); reference.steps()];
        Ok(Self {
            session: Session::new(reference),
            ranges,
            samples: 0,
        })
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
            if !self.ranges[i].observe(bytemuck::cast_slice(obs.bytes)) && invalid.is_none() {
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
