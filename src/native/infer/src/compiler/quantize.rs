//! Compile calibrated features directly to the runtime's packed INT8 format.
//! Convolution weights are signed and symmetric per output; activation bytes
//! are affine per tensor. Only the model boundaries and decoder need floats.
use super::calibration::{Calibrator, Range};
use super::params::{pack, remap};
use super::reference::{Activation, Filter, Reference};
use crate::Model;
use crate::model::Calibration;
use crate::op::{Binary, Depthwise, Op, Quant, Step};
use crate::shape::{self, Shape};
use anyhow::{Context, Result, bail, ensure};

impl Range {
    fn quant(self) -> Quant {
        let scale = ((self.max - self.min) / 255.).max(1e-12);
        Quant {
            scale,
            zero: (-self.min / scale).round_ties_even() as u8,
        }
    }
}

// A very negative SiLU input maps back to the output zero byte. Use
// the descending tail to recover codes for the high-slope part near 0.
fn silu_min(scale: f32) -> f32 {
    let (mut lo, mut hi) = (2., 40.);
    for _ in 0..16 {
        let v = (lo + hi) * 0.5;
        if -Activation::Silu.apply(-v) <= scale * 0.5 {
            hi = v;
        } else {
            lo = v;
        }
    }
    -hi
}

// Score both uncorrelated inputs (sum of squared errors) and constant
// patches (squared error of the sum). A tiny DC offset in a 3x3 edge
// filter can otherwise flip a whole region of a segmentation mask.
// The packed weights, dot product and per-output multiplier are unchanged.
fn weight_scale(row: &[f32]) -> f32 {
    let peak = row.iter().fold(0f32, |m, v| m.max(v.abs()));
    let mut best_scale = peak / 127.;
    if best_scale <= 1e-12 {
        return best_scale;
    }
    let mut best_loss = f32::INFINITY;
    // Search eighth-code intervals near full scale. Nine-tap kernels are
    // cheap enough to explore a wider range, keeping at least seven bits.
    let slack = if row.len() == 9 { 56 } else { 8 };
    for j in 0..=8 * slack {
        let scale = peak / (127. - j as f32 / 8.);
        let (mut sum, mut energy) = (0., 0.);
        for &v in row {
            let error = (v / scale).round_ties_even() * scale - v;
            energy += error * error;
            sum += error;
        }
        let loss = energy + sum * sum;
        if loss < best_loss {
            best_loss = loss;
            best_scale = scale;
        }
    }
    best_scale
}

// ONNX MatMul stores constant weights by input feature. Reuse the
// pointwise packer; the runtime supplies the activation scale per token.
fn projection(data: &[f32], dims: &[usize]) -> Result<Op> {
    let [channels, outputs] = dims[..] else {
        bail!("expected matrix weights")
    };
    ensure!(
        (1..=4096).contains(&channels) && (1..=65536).contains(&outputs),
        "unsupported projection size"
    );
    let mut weights = Vec::with_capacity(data.len());
    let mut scales = Vec::with_capacity(outputs);
    let mut row = vec![0.; channels];
    for out in 0..outputs {
        for (v, src) in row.iter_mut().zip(data.chunks_exact(outputs)) {
            *v = src[out];
        }
        ensure!(
            row.iter().all(|v| v.is_finite()),
            "non-finite projection weight"
        );
        let scale = weight_scale(&row).max(1e-12);
        scales.push(scale);
        weights.extend(
            row.iter()
                .map(|&v| (v / scale).round_ties_even().clamp(-127., 127.) as i8 as u8),
        );
    }
    let c = pack(
        [outputs, channels, 1, 1],
        &weights,
        &vec![0; outputs],
        &scales,
        Quant {
            zero: 128,
            scale: 1.,
        },
        Quant { zero: 0, scale: 1. },
    )?;
    Ok(Op::Dense(Box::new(c)))
}

impl Filter {
    fn quantize(&self, x: Quant, y: Quant) -> Result<Op> {
        let mut scales = Vec::with_capacity(self.outputs);
        let mut weights = Vec::with_capacity(self.weights.len());
        let mut biases = Vec::with_capacity(self.outputs);
        let size = self.weights.len() / self.outputs;
        for (&bias, row) in self.bias.iter().zip(self.weights.chunks_exact(size)) {
            // Nearly empty channels can still carry a bias. Keep its integer
            // representation in range without saturating the following dot.
            let scale = weight_scale(row)
                .max(bias.abs() / x.scale / (1u64 << 29) as f32)
                .max(1e-12);
            let qbias = (bias / (scale * x.scale)).round_ties_even();
            ensure!(
                qbias.is_finite() && scale.is_finite(),
                "invalid weight scale"
            );
            weights.extend(
                row.iter()
                    .map(|v| (v / scale).round_ties_even().clamp(-127., 127.) as i8 as u8),
            );
            scales.push(scale);
            biases.push(qbias as i32);
        }
        if self.depthwise {
            let mut packed = vec![0; weights.len()];
            for (c, row) in weights.chunks_exact(size).enumerate() {
                for (i, &w) in row.iter().enumerate() {
                    packed[i * self.outputs + c] = w;
                }
            }
            let scale = scales.into_iter().map(|v| x.scale * v / y.scale).collect();
            let filter = Box::new(Depthwise {
                stride: self.stride[0],
                input_zero: x.zero,
                zero: y.zero,
                weights: packed,
                bias: biases,
                scale,
            });
            Ok(if self.size == [3; 2] && self.stride[0] == self.stride[1] {
                Op::Depthwise(filter)
            } else {
                Op::SpatialDepthwise {
                    filter,
                    kernel: self.size,
                    stride_x: self.stride[1],
                }
            })
        } else {
            let geometry = [self.outputs, self.channels, self.size[0], self.stride[0]];
            Ok(Op::Conv(Box::new(pack(
                geometry, &weights, &biases, &scales, x, y,
            )?)))
        }
    }
}

#[derive(Clone, Copy)]
struct Value {
    id: usize,
    // Some means a packed NHWC image. None keeps the original float layout.
    quant: Option<Quant>,
}

#[derive(Default)]
struct Plan {
    steps: Vec<Step>,
    shapes: Vec<Shape>,
}

impl Plan {
    fn push(&mut self, name: &str, inputs: Vec<usize>, op: Op) -> Result<usize> {
        let id = self.steps.len();
        let step = Step {
            name: name.to_owned(),
            inputs,
            op,
        };
        self.shapes
            .push(shape::infer(&step, &self.shapes).with_context(|| format!("lowering {name}"))?);
        self.steps.push(step);
        Ok(id)
    }

    fn float(&mut self, value: Value) -> Result<usize> {
        let Some(q) = value.quant else {
            return Ok(value.id);
        };
        let key = self.steps[value.id].name.clone();
        let t = self.push(
            &format!("{key}.nchw"),
            vec![value.id],
            Op::Transpose(vec![0, 3, 1, 2]),
        )?;
        self.push(&format!("{key}.float"), vec![t], Op::Dequantize(q))
    }

    fn image(&mut self, v: Value, range: Range) -> Result<(usize, Quant)> {
        if let Some(q) = v.quant {
            return Ok((v.id, q));
        }
        let key = self.steps[v.id].name.clone();
        let q = range.quant();
        let id = self.push(&format!("{key}.q"), vec![v.id], Op::Quantize(q))?;
        let t = self.push(
            &format!("{key}.nhwc"),
            vec![id],
            Op::Transpose(vec![0, 2, 3, 1]),
        )?;
        Ok((t, q))
    }
}

impl Calibrator {
    /// Consume the calibration graph. Only integer convolutions and ordinary
    /// runtime operations survive this pass.
    pub fn finish(self) -> Result<Model> {
        ensure!(self.samples > 0, "expected at least one calibration frame");
        let model = self.session.into_model();
        let mut ranges = self.ranges;
        let mut uses = vec![0; model.steps()];
        for step in &model.steps {
            for &id in &step.inputs {
                uses[id] += 1;
            }
        }
        let mut clips = vec![None; model.steps()];
        for (i, s) in model.steps.iter().enumerate() {
            let Op::Calibration(layer) = &s.op else {
                continue;
            };
            let Reference::Activate(activation) = &**layer else {
                continue;
            };
            let src = s.inputs[0];
            if uses[src] != 1
                || !matches!(&model.steps[src].op,Op::Calibration(op) if matches!(**op,Reference::Conv(_)))
            {
                continue;
            }
            match activation {
                Activation::HardSigmoid { .. } | Activation::Erf | Activation::Gelu => {}
                Activation::Clip(_) => clips[src] = Some(i),
                Activation::Silu => {
                    let hist = self.tails[src].as_ref().context("missing SiLU histogram")?;
                    let high = hist.upper(ranges[src].max);
                    ranges[src].max = high;
                    ranges[i].max = activation.apply(high);
                    ranges[src].min = ranges[src].min.max(silu_min(ranges[i].quant().scale));
                }
            }
        }
        let mut plan = Plan::default();
        let mut calibration = vec![];
        let mut values: Vec<Value> = Vec::with_capacity(model.steps());
        for (i, Step { name, inputs, op }) in model.steps.into_iter().enumerate() {
            let q = ranges[clips[i].unwrap_or(i)].quant();
            let packed = |id, scale| Value {
                id,
                quant: Some(scale),
            };
            let v = |k: usize| values[inputs[k]];
            let dims = &model.shapes[i].dims;
            let mut unit = Calibration::Implicit;
            let value = match op {
                Op::Calibration(layer) => match *layer {
                    Reference::Conv(filter) => {
                        let (src, x) = plan.image(v(0), ranges[inputs[0]])?;
                        unit = Calibration::Output(q);
                        let kernel = filter.quantize(x, q)?;
                        packed(plan.push(&name, vec![src], kernel)?, q)
                    }
                    Reference::Activate(f) => {
                        if clips[inputs[0]] == Some(i) {
                            v(0)
                        } else {
                            let (src, x) = plan.image(v(0), ranges[inputs[0]])?;
                            if matches!(f, Activation::Silu) {
                                unit = Calibration::Silu {
                                    linear: x,
                                    output: q,
                                };
                            }
                            let table = (0..=255)
                                .map(|b| {
                                    let raw = (b as f32 - x.zero as f32) * x.scale;
                                    ((f.apply(raw) / q.scale).round_ties_even() + q.zero as f32)
                                        as u8
                                })
                                .collect();
                            packed(plan.push(&name, vec![src], Op::Lookup(table))?, q)
                        }
                    }
                    Reference::MaxPool2 | Reference::MaxPoolSame(_) => {
                        let (src, x) = plan.image(v(0), ranges[inputs[0]])?;
                        let pool = if let Reference::MaxPoolSame(size) = *layer {
                            Op::MaxPool { size }
                        } else {
                            Op::MaxPool2x2
                        };
                        packed(plan.push(&name, vec![src], pool)?, x)
                    }
                    Reference::Mean3x2 => {
                        let (src, x) = plan.image(v(0), ranges[inputs[0]])?;
                        packed(plan.push(&name, vec![src], Op::Mean3x2([x, q]))?, q)
                    }
                    Reference::GlobalMean => {
                        let (src, x) = plan.image(v(0), ranges[inputs[0]])?;
                        packed(plan.push(&name, vec![src], Op::GlobalMean([x, q]))?, q)
                    }
                    Reference::Nearest2x => {
                        let (src, x) = plan.image(v(0), ranges[inputs[0]])?;
                        let [1, c, h, w] = dims[..] else {
                            bail!("expected NCHW resize")
                        };
                        let flat = plan.push(
                            &format!("{name}.rows"),
                            vec![src],
                            Op::Reshape(vec![h * w / 4, c]),
                        )?;
                        let indices = (0..h * w)
                            .map(|j| (j / w / 2) * (w / 2) + (j % w) / 2)
                            .collect();
                        let up = Op::GatherRows {
                            dims: vec![1, h, w],
                            indices,
                        };
                        packed(plan.push(&name, vec![flat], up)?, x)
                    }
                },
                Op::Slice { start, dims } if v(0).quant.is_some() => {
                    let nhwc = |x: &[usize]| vec![x[0], x[2], x[3], x[1]];
                    let op = Op::Slice {
                        start: nhwc(&start),
                        dims: nhwc(&dims),
                    };
                    Value {
                        id: plan.push(&name, vec![v(0).id], op)?,
                        quant: v(0).quant,
                    }
                }
                Op::Resize { height, width }
                    if v(0).quant.is_some()
                        && i + 1 < ranges.len()
                        && model.shapes[inputs[0]].dims[2..] == [height / 2, width / 2]
                        && height % 2 == 0
                        && width % 2 == 0 =>
                {
                    Value {
                        id: plan.push(&name, vec![v(0).id], Op::Upsample2x)?,
                        quant: v(0).quant,
                    }
                }
                Op::Binary(Binary::Mul)
                    if v(0).quant.is_some()
                        && v(1).quant.is_some()
                        && dims.len() == 4
                        && model.shapes[inputs[0]].dims == *dims
                        && model.shapes[inputs[1]].dims == [1, dims[1], 1, 1] =>
                {
                    let gate = Op::ChannelScale([v(0).quant.unwrap(), v(1).quant.unwrap(), q]);
                    packed(plan.push(&name, vec![v(0).id, v(1).id], gate)?, q)
                }
                Op::Binary(Binary::Add)
                    if v(0).quant.is_some()
                        && v(1).quant.is_some()
                        && model.shapes[inputs[0]].dims == model.shapes[inputs[1]].dims =>
                {
                    let add = Op::QuantAdd([v(0).quant.unwrap(), v(1).quant.unwrap(), q]);
                    packed(plan.push(&name, vec![v(0).id, v(1).id], add)?, q)
                }
                Op::Concat { axis: 1, .. }
                    if dims.len() == 4 && inputs.iter().all(|&j| values[j].quant.is_some()) =>
                {
                    unit = Calibration::Output(q);
                    let tables = inputs
                        .iter()
                        .map(|&j| remap(values[j].quant.unwrap(), q))
                        .collect();
                    let ids = inputs.iter().map(|&j| values[j].id).collect();
                    packed(plan.push(&name, ids, Op::Concat { axis: 3, tables })?, q)
                }
                Op::MatMul if matches!(plan.steps[v(1).id].op, Op::Constant { .. }) => {
                    let Op::Constant { dims, data } = &plan.steps[v(1).id].op else {
                        unreachable!()
                    };
                    let op = projection(data, dims)?;
                    let input = plan.float(v(0))?;
                    Value {
                        id: plan.push(&name, vec![input], op)?,
                        quant: None,
                    }
                }
                other => {
                    let ids = inputs
                        .iter()
                        .map(|&j| plan.float(values[j]))
                        .collect::<Result<_>>()?;
                    Value {
                        id: plan.push(&name, ids, other)?,
                        quant: None,
                    }
                }
            };
            if unit != Calibration::Implicit {
                calibration.resize(plan.steps.len(), Calibration::Implicit);
                calibration[value.id] = unit;
            }
            values.push(value);
        }
        let last = plan.float(*values.last().context("missing quantized output")?)?;
        ensure!(
            last + 1 == plan.steps.len()
                && plan.shapes[last].dims == model.shapes.last().unwrap().dims,
            "invalid output layout"
        );
        // Fusion retains the consumer ID. Record its units in compacted order,
        // ignoring operations replaced by a different kernel such as DFL.
        let mut units = Vec::new();
        let steps = super::optimize::optimize_with(plan.steps, &plan.shapes, |i, op| {
            units.push(match op {
                Op::Conv(_) | Op::Concat { .. } => calibration.get(i).copied().unwrap_or_default(),
                _ => Calibration::Implicit,
            });
        });
        let mut result = Model::prepare(steps)?;
        // Only the full detector needs an alternative execution plan. Keep
        // existing search, segmentation and OCR artifacts byte-compatible.
        if result
            .steps
            .iter()
            .any(|s| matches!(s.op, Op::Distribution(_)))
            && !result
                .steps
                .iter()
                .any(|s| matches!(s.op, Op::Sample { .. }))
        {
            result.calibration = units;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discarded_silu_tail_rounds_to_zero() {
        for step in [1e-12, 0.0001, 0.02, 0.15, 0.9] {
            let min = silu_min(step);
            for offset in [0., 0.5, 2., 100.] {
                assert_eq!(
                    (Activation::Silu.apply(min - offset) / step).round_ties_even(),
                    0.
                );
            }
        }
    }

    #[test]
    fn rounding_a_high_pass_filter_preserves_constant_patches() {
        let row = [-1., -1., -1., -1., 8., -1., -1., -1., -1.];
        let scale = weight_scale(&row);
        let dc: f32 = row
            .iter()
            .map(|v| (v / scale).round_ties_even() * scale)
            .sum();
        assert_eq!(dc, 0.);
    }

    #[test]
    fn constant_and_zero_filters_do_not_overflow_the_bias() -> Result<()> {
        let real = Range { min: -1., max: 1. }.quant();
        let f = Filter {
            outputs: 2,
            channels: 1,
            size: [1; 2],
            stride: [1; 2],
            depthwise: false,
            weights: vec![0., 0.],
            bias: vec![0., -0.25],
        };
        let Op::Conv(c) = f.quantize(real, real)? else {
            panic!("expected packed convolution")
        };
        c.validate()?;
        assert_eq!(c.bias[0], 0);
        assert!((c.bias[1] as f32 * c.scale[1] * real.scale + 0.25).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn weights_use_independent_scales_and_fold_the_activation_zero() -> Result<()> {
        let q = Quant {
            scale: 0.25,
            zero: 113,
        };
        let f = Filter {
            outputs: 2,
            channels: 2,
            size: [1; 2],
            stride: [1; 2],
            depthwise: false,
            weights: vec![-1., 0.5, 0.01, -0.01],
            bias: vec![0.; 2],
        };
        let Op::Conv(c) = f.quantize(q, q)? else {
            panic!("expected packed convolution")
        };
        c.validate()?;
        assert_eq!(&c.weights[4..6], &[127, (-127i8) as u8]);
        assert_eq!(c.bias[1], 0);
        let sum = i32::from(c.weights[0] as i8) + i32::from(c.weights[1] as i8);
        assert_eq!(c.bias[0] + 113 * sum, 0);
        Ok(())
    }
}
