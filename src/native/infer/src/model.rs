use crate::op::{Op, Step};
use crate::shape::{self, Kind, Shape};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAGIC: &[u8] = b"PETIT\x02";
const MAX_ARENA_WORDS: usize = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Artifact {
    fused_resize: bool,
    steps: Vec<Step>,
    offsets: Vec<usize>,
}

/// A single-input, single-output graph with a concrete storage plan. No ONNX runtime or parser is
/// required to load a compiled artifact.
pub struct Model {
    pub(crate) fused_resize: bool,
    pub(crate) steps: Vec<Step>,
    pub(crate) shapes: Vec<Shape>,
    pub(crate) offsets: Vec<usize>,
    pub(crate) words: usize,
}

impl Model {
    pub fn load(bytes: &[u8]) -> Result<Self> {
        let data = bytes
            .strip_prefix(MAGIC)
            .context("unknown petit model format")?;
        let (artifact, rest): (Artifact, _) = postcard::take_from_bytes(data)?;
        ensure!(rest.is_empty(), "trailing model data");
        let mut model = Self::prepare(artifact.steps)?;
        model.fused_resize = artifact.fused_resize;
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
        let mut bytes = MAGIC.to_vec();
        bytes.extend(postcard::to_stdvec(&Artifact {
            fused_resize: self.fused_resize,
            steps: self.steps,
            offsets: self.offsets,
        })?);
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
