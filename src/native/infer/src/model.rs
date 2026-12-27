use crate::op::{Op, Quant, Step};
use crate::shape::{self, Kind, Shape};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAGIC: &[u8] = b"PETIT\x02";
const CALIBRATED: &[u8] = b"PETIT\x03";
const MAX_ARENA_WORDS: usize = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Artifact {
    fused_resize: bool,
    steps: Vec<Step>,
    offsets: Vec<usize>,
}

/// Absolute units lost when the CPU compiler folds scale ratios into
/// convolution multipliers, activation lookups and concatenation tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum Calibration {
    #[default]
    Implicit,
    Output(Quant),
    Silu {
        linear: Quant,
        output: Quant,
    },
}

impl Calibration {
    fn validate(self, op: &Op) -> Result<()> {
        match (self, op) {
            (Self::Implicit, _) => Ok(()),
            (Self::Output(q), Op::Conv(c)) if c.activation.is_empty() && c.zero == q.zero => {
                q.validate()
            }
            (Self::Output(q), Op::Concat { .. }) => q.validate(),
            (Self::Silu { linear, output }, Op::Conv(c))
                if !c.activation.is_empty() && c.zero == linear.zero =>
            {
                linear.validate()?;
                output.validate()
            }
            _ => anyhow::bail!("invalid calibration for {}", op.label()),
        }
    }
}

/// A single-input, single-output graph with a concrete storage plan. No ONNX runtime or parser is
/// required to load a compiled artifact.
pub struct Model {
    pub(crate) fused_resize: bool,
    pub(crate) steps: Vec<Step>,
    pub(crate) shapes: Vec<Shape>,
    pub(crate) offsets: Vec<usize>,
    pub(crate) words: usize,
    pub(crate) calibration: Vec<Calibration>,
}

/// Static work per CPU tape step. Count a multiply-accumulate once. Tensor
/// bytes describe logical operands, not cache misses or physical bus traffic.
#[derive(Clone, Copy, Debug, Default)]
pub struct LayerWork {
    /// INT8 convolutions and dense projections, excluding SIMD channel padding.
    pub int8_macs: u64,
    /// One read of each input and one write of the output. Aliases cost zero.
    pub tensor_bytes: u64,
    /// Packed filter weights, bias, multipliers and activation lookup table.
    pub filter_bytes: u64,
}

impl Model {
    pub fn load(bytes: &[u8]) -> Result<Self> {
        let calibrated = bytes.starts_with(CALIBRATED);
        let data = bytes
            .strip_prefix(if calibrated { CALIBRATED } else { MAGIC })
            .context("unknown petit model format")?;
        let (artifact, rest): (Artifact, _) = postcard::take_from_bytes(data)?;
        let (units, rest): (Vec<Calibration>, _) = if calibrated {
            let (units, rest): (Vec<Calibration>, _) = postcard::take_from_bytes(rest)?;
            ensure!(
                units.len() == artifact.steps.len(),
                "incomplete calibration"
            );
            for (&unit, step) in units.iter().zip(&artifact.steps) {
                unit.validate(&step.op)?;
            }
            (units, rest)
        } else {
            (vec![], rest)
        };
        ensure!(rest.is_empty(), "trailing model data");
        let mut model = Self::prepare(artifact.steps)?;
        model.fused_resize = artifact.fused_resize;
        model.calibration = units;
        // Do not accept overlapping buffers or stale layout metadata.
        ensure!(artifact.offsets == model.offsets, "invalid tensor offsets");
        Ok(model)
    }

    #[cfg(feature = "compiler")]
    pub fn with_fused_resize(mut self) -> Self {
        self.fused_resize = true;
        self
    }

    #[cfg(feature = "compiler")]
    pub fn encode(self) -> Result<Vec<u8>> {
        let mut bytes = if self.calibration.is_empty() {
            MAGIC
        } else {
            CALIBRATED
        }
        .to_vec();
        bytes.extend(postcard::to_stdvec(&Artifact {
            fused_resize: self.fused_resize,
            steps: self.steps,
            offsets: self.offsets,
        })?);
        if !self.calibration.is_empty() {
            bytes.extend(postcard::to_stdvec(&self.calibration)?);
        }
        Ok(bytes)
    }

    pub(crate) fn prepare(steps: Vec<Step>) -> Result<Self> {
        ensure!(!steps.is_empty(), "empty model");
        let shapes = infer_shapes(&steps, None)?;
        let (offsets, words) = layout(&steps, &shapes)?;
        Ok(Self {
            fused_resize: false,
            steps,
            shapes,
            offsets,
            words,
            calibration: vec![],
        })
    }

    pub fn is_text_line(&self) -> bool {
        matches!(self.steps[0].op, Op::TextLine(_))
    }

    // Compute the complete candidate layout first. A rejected input size
    // must leave the previous frame's shape, offsets and arena usable.
    pub(crate) fn replan(&mut self, input: Op) -> Result<()> {
        let first = Step {
            name: self.steps[0].name.clone(),
            inputs: vec![],
            op: input,
        };
        let shapes = infer_shapes(&self.steps, Some(&first))?;
        let (offsets, words) = layout(&self.steps, &shapes)?;
        self.steps[0] = first;
        self.shapes = shapes;
        self.offsets = offsets;
        self.words = words;
        Ok(())
    }

    pub fn input_shape(&self) -> &[usize] {
        &self.shapes[0].dims
    }

    /// The packed tensor can replace the input only if nothing else reads
    /// the original floats or the intermediate planar bytes.
    pub(crate) fn packed_input(&self) -> Option<Quant> {
        const UNIT: Quant = Quant {
            scale: 1. / 255.,
            zero: 0,
        };
        let [input, quant, layout, rest @ ..] = self.steps.as_slice() else {
            return None;
        };
        let Op::Quantize(unit) = quant.op else {
            return None;
        };
        (matches!(input.op, Op::Input(_))
            && unit == UNIT
            && layout.inputs == [1]
            && matches!(&layout.op, Op::Transpose(p) if p == &[0, 2, 3, 1])
            && rest.iter().all(|s| s.inputs.iter().all(|&i| i >= 2)))
        .then_some(unit)
    }

    /// Recognize a [boxes, sigmoid(scores)] detector. The score input must
    /// be live at the projection, and a skipped anchor must never influence
    /// another anchor's coordinates. Unknown heads use the dense kernel.
    pub(crate) fn anchor_logits(&self, projection: usize) -> Option<usize> {
        let (last, body) = self.steps.split_last()?;
        let [boxes, scores] = *last.inputs.as_slice() else {
            return None;
        };
        if !matches!(&last.op, Op::Concat { axis: 1, tables } if tables.is_empty())
            || !matches!(body[scores].op, Op::Sigmoid)
        {
            return None;
        }
        let logits = body[scores].inputs[0];
        let n = self.shapes[projection].dims[2];
        if logits >= projection
            || scores <= projection
            || self.shapes[boxes].dims != [1, 4, n]
            || !matches!(self.shapes[logits].dims[..], [1, _, count] if count == n)
        {
            return None;
        }
        // Moving the singleton channel from [1,4,N,1] to [1,1,4,N]
        // preserves linear order. All subsequent operations must keep N
        // as the innermost axis, including both halves of the box.
        for (i, step) in body.iter().enumerate().skip(projection + 1) {
            let shape = &self.shapes[i].dims;
            if matches!(step.op, Op::Constant { .. }) {
                continue;
            }
            if shape.last() != Some(&n) {
                return None;
            }
            if step.inputs.contains(&projection) {
                if !matches!(&step.op, Op::Transpose(p) if p == &[0, 3, 1, 2]) {
                    return None;
                }
            } else {
                match &step.op {
                    Op::Dequantize(_)
                    | Op::Reshape(_)
                    | Op::Slice { .. }
                    | Op::Binary(_)
                    | Op::Sigmoid => {}
                    Op::Concat { axis, .. } if *axis + 1 < shape.len() => {}
                    _ => return None,
                }
            }
        }
        Some(logits)
    }

    pub fn output_shape(&self) -> &[usize] {
        &self.shapes.last().unwrap().dims
    }
    pub fn steps(&self) -> usize {
        self.steps.len()
    }
    pub fn arena_bytes(&self) -> usize {
        self.words * 4
    }
    pub fn unshared_bytes(&self) -> usize {
        self.shapes.iter().map(|s| s.words() * 4).sum()
    }

    /// Indexed like Observation::index, including input at zero. A packed
    /// RGB run skips the first two transforms; count only observed steps.
    pub fn layer_work(&self) -> impl ExactSizeIterator<Item = LayerWork> + '_ {
        self.steps.iter().enumerate().map(|(i, step)| {
            let bytes = |index: usize| {
                let shape = &self.shapes[index];
                shape.len() as u64 * if shape.kind == Kind::Float { 4 } else { 1 }
            };
            let (taps, filter_bytes) = match &step.op {
                Op::Input(_) | Op::TextLine(_) | Op::Reshape(_) => return LayerWork::default(),
                Op::Conv(c) | Op::Dense(c) => (
                    c.channels * c.kernel * c.kernel,
                    c.weights.len() + 8 * c.bias.len() + c.activation.len(),
                ),
                Op::Depthwise(c) | Op::SpatialDepthwise { filter: c, .. } => (
                    c.weights.len() / c.bias.len(),
                    c.weights.len() + 8 * c.bias.len(),
                ),
                _ => (0, 0),
            };
            LayerWork {
                int8_macs: self.shapes[i].len() as u64 * taps as u64,
                tensor_bytes: bytes(i) + step.inputs.iter().copied().map(bytes).sum::<u64>(),
                filter_bytes: filter_bytes as u64,
            }
        })
    }
}

fn infer_shapes(steps: &[Step], first: Option<&Step>) -> Result<Vec<Shape>> {
    let mut shapes = Vec::with_capacity(steps.len());
    for step in std::iter::once(first.unwrap_or(&steps[0])).chain(&steps[1..]) {
        let shape = shape::infer(step, &shapes)
            .with_context(|| format!("{} ({})", step.name, step.op.label()))?;
        shapes.push(shape);
    }
    ensure!(
        shapes.last().unwrap().kind == Kind::Float,
        "expected float output"
    );
    Ok(shapes)
}

// Reuse only after the last consumer. Views extend their owner's lifetime,
// including chains of reshapes with fan-out. Offsets count f32 words.
fn layout(steps: &[Step], shapes: &[Shape]) -> Result<(Vec<usize>, usize)> {
    let mut last: Vec<_> = (0..steps.len()).collect();
    for (i, s) in steps.iter().enumerate().rev() {
        let until = if matches!(s.op, Op::Reshape(_)) {
            last[i]
        } else {
            i
        };
        for &src in &s.inputs {
            last[src] = last[src].max(until);
        }
    }
    let mut ends = vec![Vec::new(); steps.len()];
    let mut offsets = Vec::with_capacity(steps.len());
    let mut free = BTreeMap::<usize, usize>::new();
    let mut top = 0usize;
    for (i, s) in steps.iter().enumerate() {
        for &(mut start, mut len) in &ends[i] {
            if let Some((&left, &size)) = free.range(..start).next_back()
                && left + size == start
            {
                free.remove(&left);
                start = left;
                len += size;
            }
            if let Some(right) = free.remove(&(start + len)) {
                len += right;
            }
            free.insert(start, len);
        }
        if let Op::Reshape(_) = s.op {
            offsets.push(offsets[s.inputs[0]]);
            continue;
        }
        let len = shapes[i].words().next_multiple_of(16);
        let slot = free
            .iter()
            .filter(|(_, n)| **n >= len)
            .min_by_key(|(_, n)| **n)
            .map(|(&a, &b)| (a, b));
        let start = if let Some((start, size)) = slot {
            free.remove(&start);
            if size > len {
                free.insert(start + len, size - len);
            }
            start
        } else {
            let start = top;
            top = top.checked_add(len).context("arena overflow")?;
            ensure!(top <= MAX_ARENA_WORDS, "arena exceeds 512 MiB");
            start
        };
        offsets.push(start);
        if last[i] + 1 < steps.len() {
            ends[last[i] + 1].push((start, len));
        }
    }
    Ok((offsets, top))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::Binary;

    fn step(op: Op, inputs: &[usize]) -> Step {
        Step {
            op,
            inputs: inputs.to_owned(),
            name: String::new(),
        }
    }

    #[test]
    fn views_keep_their_source_alive_across_a_branch() -> Result<()> {
        let model = Model::prepare(vec![
            step(Op::Input(vec![64]), &[]),
            step(Op::Sigmoid, &[0]),
            step(Op::Reshape(vec![4, 16]), &[0]),
            step(Op::Reshape(vec![64]), &[2]),
            step(Op::Sigmoid, &[1]),
            step(Op::Sigmoid, &[4]),
            step(Op::Binary(Binary::Add), &[3, 5]),
        ])?;
        assert_eq!(model.offsets[0], model.offsets[3]);
        assert_ne!(model.offsets[0], model.offsets[4]);
        assert_ne!(model.offsets[0], model.offsets[5]);
        assert_eq!(model.arena_bytes(), 3 * 64 * 4);
        Ok(())
    }

    #[test]
    #[cfg(feature = "compiler")]
    fn calibration_must_match_the_compacted_tape() -> Result<()> {
        let model = || Model::prepare(vec![step(Op::Input(vec![1]), &[]), step(Op::Sigmoid, &[0])]);
        let legacy = model()?.encode()?;
        assert!(Model::load(&legacy)?.calibration.is_empty());

        let mut partial = model()?;
        partial.calibration = vec![Calibration::Implicit];
        assert!(Model::load(&partial.encode()?).is_err());

        let mut misplaced = model()?;
        misplaced.calibration = vec![
            Calibration::Implicit,
            Calibration::Output(Quant { scale: 1., zero: 0 }),
        ];
        assert!(Model::load(&misplaced.encode()?).is_err());
        Ok(())
    }

    #[test]
    fn invalid_artifact_cannot_alias_the_input_and_output() {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(
            postcard::to_stdvec(&Artifact {
                steps: vec![step(Op::Input(vec![16]), &[]), step(Op::Sigmoid, &[0])],
                offsets: vec![0, 0],
                fused_resize: false,
            })
            .unwrap(),
        );
        assert!(Model::load(&bytes).is_err());
    }
}
