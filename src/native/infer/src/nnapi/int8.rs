//! Lower a validated CPU tape to NNAPI while keeping intermediate values in NHWC.
use super::{Operation, Plan};
use crate::{
    Model,
    model::Calibration,
    op::{Binary, Conv, Op, Quant},
};
use anyhow::{Context, Result, bail, ensure};

/// Add and dequantize consume absolute scales. Propagate those constraints
/// backwards through lossless layout changes and scale-preserving resizes.
fn scales(model: &Model) -> Result<Vec<Option<Quant>>> {
    let mut known = vec![None; model.steps.len()];
    for (id, step) in model.steps.iter().enumerate().rev() {
        let output = known[id];
        let mut require = |index: usize, q: Quant| -> Result<()> {
            ensure!(
                known[index].replace(q).is_none_or(|prev| prev == q),
                "inconsistent quantization at {index}"
            );
            Ok(())
        };
        if let Some(&unit) = model.calibration.get(id) {
            match unit {
                Calibration::Implicit => {}
                Calibration::Output(q) | Calibration::Silu { output: q, .. } => require(id, q)?,
            }
        }
        match step.op {
            Op::QuantAdd([x, y, z]) => {
                require(step.inputs[0], x)?;
                require(step.inputs[1], y)?;
                require(id, z)?;
            }
            Op::Quantize(q) => require(id, q)?,
            Op::Dequantize(q) => require(step.inputs[0], q)?,
            Op::Transpose(_) | Op::Upsample2x => {
                if let Some(q) = output {
                    require(step.inputs[0], q)?;
                }
            }
            _ => {}
        }
    }
    Ok(known)
}

/// Undo the CPU 16-output/4-input tiling and the unsigned activation
/// zero-point compensation. NNAPI subtracts the zero point itself.
fn unpack(c: &Conv) -> Result<(Vec<u8>, Vec<i32>)> {
    let count = c.kernel * c.kernel * c.channels;
    let mut weights = Vec::with_capacity(c.outputs * count);
    let mut bias = Vec::with_capacity(c.outputs);
    for o in 0..c.outputs {
        let mut sum = 0i64;
        let base = (o / 16) * 16 * c.depth() + (o % 16) * 4;
        for i in 0..count {
            let w = c.weights[base + (i / 4) * 64 + i % 4];
            sum += i64::from(w as i8);
            weights.push(w);
        }
        bias.push(i32::try_from(
            i64::from(c.bias[o]) + sum * i64::from(c.pad_value),
        )?);
    }
    Ok((weights, bias))
}

struct Filter<'a> {
    dims: [usize; 4],
    depthwise: bool,
    stride: usize,
    weights: Vec<u8>,
    bias: Vec<i32>,
    multipliers: &'a [f32],
    input_zero: u8,
    zero: u8,
}

impl Plan {
    fn convolution(
        &mut self,
        src: u32,
        dims: &[usize],
        filter: Filter<'_>,
        output: Option<Quant>,
    ) -> Result<u32> {
        let x = self.operands[src as usize]
            .quant
            .context("expected quantized input")?;
        // A convolution-only edge carries bytes, not an absolute unit. Choose
        // a binary unit for it and compensate on both adjacent filters. The
        // CPU tape stores the invariant multiplier x.scale * w.scale / y.scale.
        let y = output.unwrap_or(Quant {
            scale: 1. / 128.,
            zero: filter.zero,
        });
        ensure!(
            x.zero == filter.input_zero && y.zero == filter.zero,
            "convolution zero point mismatch"
        );
        let scales = filter
            .multipliers
            .iter()
            .map(|m| m * y.scale / x.scale)
            .collect::<Vec<_>>();
        ensure!(scales.iter().all(|s| s.is_finite() && *s > 0.));
        let axis = if filter.depthwise { 3 } else { 0 };
        ensure!(filter.dims[axis] == scales.len() && scales.len() == filter.bias.len());
        let w = self.operand(11, &filter.dims, filter.weights);
        self.operands[w as usize].channels = Some((axis as u32, scales));
        let bias = self.operand(
            4,
            &[filter.bias.len()],
            filter.bias.into_iter().flat_map(i32::to_le_bytes).collect(),
        );
        let mut args = vec![src, w, bias];
        let code = self.conv_params(
            &mut args,
            [filter.dims[1], filter.dims[2]],
            [filter.stride; 2],
            filter.depthwise,
        );
        Ok(self.quantized(code, args, dims, y))
    }

    fn quantized(&mut self, code: i32, inputs: Vec<u32>, dims: &[usize], q: Quant) -> u32 {
        let output = self.operand(5, dims, vec![]);
        self.operands[output as usize].quant = Some(q);
        self.operations.push(Operation {
            code,
            inputs,
            output,
        });
        output
    }

    pub(super) fn from_int8(model: &Model) -> Result<Self> {
        ensure!(
            model.input_shape() == model.output_shape(),
            "expected same-size image logits"
        );
        let (mut plan, ids) = Self::lower(model, |_| true, None, false)?;
        let perm = plan.permutation([0, 3, 1, 2]);
        plan.emit(
            37,
            vec![*ids.last().context("empty graph")?, perm],
            model.output_shape(),
        );
        Ok(plan)
    }

    pub(super) fn lower(
        model: &Model,
        enabled: impl Fn(usize) -> bool,
        input: Option<Quant>,
        relaxed: bool,
    ) -> Result<(Self, Vec<u32>)> {
        let known = scales(model)?;
        let mut plan = Plan::default();
        let mut ids = vec![0u32; model.steps()];
        for (index, (step, shape)) in model.steps.iter().zip(&model.shapes).enumerate() {
            if !enabled(index) {
                continue;
            }
            let mut args = step.inputs.iter().map(|&i| ids[i]).collect::<Vec<_>>();
            let dims = &shape.dims;
            let to_nhwc = || -> Result<[usize; 4]> {
                let [n, c, h, w] = dims[..] else {
                    bail!("expected image")
                };
                Ok([n, h, w, c])
            };
            let id = match &step.op {
                Op::Input(_) if input.is_some() => {
                    let id = plan.operand(5, &to_nhwc()?, vec![]);
                    plan.operands[id as usize].quant = input;
                    id
                }
                Op::Quantize(_) if input.is_some() && index == 1 => args[0],
                Op::Input(_) => {
                    let input = plan.tensor(dims, &[]);
                    let perm = plan.permutation([0, 2, 3, 1]);
                    plan.emit(37, vec![input, perm], &to_nhwc()?)
                }
                Op::Constant { data, .. } => {
                    let shape = to_nhwc()?;
                    ensure!(shape[1..3] == [1, 1]);
                    plan.tensor(&shape, data)
                }
                Op::Binary(op) => {
                    let code = match op {
                        Binary::Sub => 36,
                        Binary::Div => 30,
                        _ => bail!("unsupported image transform"),
                    };
                    args.push(plan.int(0));
                    plan.emit(code, args, &to_nhwc()?)
                }
                Op::Quantize(q) => plan.quantized(72, args, &to_nhwc()?, *q),
                Op::Transpose(perm) if matches!(perm.as_slice(), [0, 2, 3, 1] | [0, 3, 1, 2]) => {
                    // The input is already NHWC. Delay the final NCHW conversion
                    // until after the floating point resize.
                    let expected = if perm.as_slice() == [0, 2, 3, 1] {
                        dims.as_slice().try_into()?
                    } else {
                        to_nhwc()?
                    };
                    let src = &plan.operands[args[0] as usize];
                    ensure!(
                        src.quant.is_some() && src.dims == expected.map(|v| v as u32),
                        "unexpected transpose"
                    );
                    args[0]
                }
                Op::Conv(c) => {
                    let linear = match model.calibration.get(index) {
                        Some(Calibration::Silu { linear, .. }) => Some(*linear),
                        _ if c.activation.is_empty() => known[index],
                        _ => bail!("unsupported fused lookup"),
                    };
                    let (weights, bias) = unpack(c)?;
                    let v = plan.convolution(
                        args[0],
                        dims,
                        Filter {
                            dims: [c.outputs, c.kernel, c.kernel, c.channels],
                            depthwise: false,
                            stride: c.stride,
                            weights,
                            bias,
                            multipliers: &c.scale[..c.outputs],
                            input_zero: c.pad_value,
                            zero: c.zero,
                        },
                        linear,
                    )?;
                    if c.activation.is_empty() {
                        v
                    } else if relaxed && args[0] == 0 {
                        // The first gate is sensitive to rounding. Keep the convolution
                        // integer, performing only this activation in relaxed float.
                        let x = plan.emit(6, vec![v], dims);
                        let gate = plan.emit(14, vec![x], dims);
                        let none = plan.int(0);
                        let y = plan.emit(18, vec![x, gate, none], dims);
                        plan.quantized(
                            72,
                            vec![y],
                            dims,
                            known[index].context("missing SiLU scale")?,
                        )
                    } else {
                        // NNAPI has no SiLU. LOGISTIC requires this exact output scale.
                        let gate = plan.quantized(
                            14,
                            vec![v],
                            dims,
                            Quant {
                                scale: 1. / 256.,
                                zero: 0,
                            },
                        );
                        let none = plan.int(0);
                        plan.quantized(
                            18,
                            vec![v, gate, none],
                            dims,
                            known[index].context("missing SiLU scale")?,
                        )
                    }
                }
                Op::Depthwise(c) => plan.convolution(
                    args[0],
                    dims,
                    Filter {
                        dims: [1, 3, 3, c.bias.len()],
                        depthwise: true,
                        stride: c.stride,
                        weights: c.weights.clone(),
                        bias: c.bias.clone(),
                        multipliers: &c.scale,
                        input_zero: c.input_zero,
                        zero: c.zero,
                    },
                    known[index],
                )?,
                Op::QuantAdd([_, _, q]) => {
                    args.push(plan.int(0));
                    plan.quantized(0, args, dims, *q)
                }
                Op::Concat { axis: 3, .. } if dims.len() == 4 => {
                    args.push(plan.int(3));
                    plan.quantized(2, args, dims, known[index].context("missing concat scale")?)
                }
                Op::Slice { start, .. } if dims.len() == 4 => {
                    let q = plan.input_unit(args[0])?;
                    for v in [start, dims] {
                        args.push(plan.permutation(std::array::from_fn(|k| v[k] as i32)));
                    }
                    plan.quantized(86, args, dims, q)
                }
                Op::MaxPool { size } if dims.len() == 4 => {
                    let q = plan.input_unit(args[0])?;
                    let pad = size / 2;
                    args.extend([pad, pad, pad, pad, 1, 1, *size, *size, 0].map(|n| plan.int(n)));
                    plan.quantized(17, args, dims, q)
                }
                // A flattened NHWC view feeding a nearest-neighbor gather.
                // Keep the actual image operand and verify the full sampling grid.
                Op::Reshape(_) if dims.len() == 2 => {
                    let src = &plan.operands[args[0] as usize];
                    ensure!(
                        src.dims.len() == 4 && src.dims[3] as usize == dims[1],
                        "unexpected row view"
                    );
                    args[0]
                }
                Op::GatherRows { indices, .. } if dims.len() == 4 => {
                    plan.nearest(args[0], dims, indices)?
                }
                Op::Dequantize(_) => plan.emit(6, args, &to_nhwc()?),
                Op::Resize { .. } | Op::Upsample2x => {
                    let q = plan.operands[args[0] as usize].quant;
                    let shape = if q.is_some() {
                        dims.as_slice().try_into()?
                    } else {
                        to_nhwc()?
                    };
                    plan.resize_params(&mut args, shape[1], shape[2]);
                    match q {
                        Some(q) => plan.quantized(23, args, &shape, q),
                        None => plan.emit(23, args, &shape),
                    }
                }
                _ => bail!("unsupported NNAPI layer {}", step.name),
            };
            ids[index] = id;
        }
        Ok((plan, ids))
    }

    fn input_unit(&self, input: u32) -> Result<Quant> {
        self.operands[input as usize]
            .quant
            .context("expected quantized image")
    }

    fn nearest(&mut self, src: u32, dims: &[usize], indices: &[usize]) -> Result<u32> {
        let [1, h, w, c] = dims[..] else {
            bail!("expected a single image")
        };
        let input = &self.operands[src as usize];
        ensure!(
            h % 2 == 0
                && w % 2 == 0
                && input.dims == [1, (h / 2) as u32, (w / 2) as u32, c as u32]
                && indices.len() == h * w
                && indices
                    .iter()
                    .enumerate()
                    .all(|(i, &j)| j == (i / w / 2) * (w / 2) + (i % w) / 2),
            "gather is not a nearest 2x resize"
        );
        let q = self.input_unit(src)?;
        let args = vec![src, self.int(w), self.int(h), self.operand(6, &[], vec![0])];
        Ok(self.quantized(94, args, dims, q))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::{Depthwise, Step};

    #[test]
    fn restores_signed_filters_and_residual_units_across_resize() -> Result<()> {
        let x = Quant {
            scale: 0.125,
            zero: 10,
        };
        let y = Quant {
            scale: 0.25,
            zero: 3,
        };
        let mut weights = vec![0; 64];
        weights[..8].copy_from_slice(&[255, 2, 0, 0, 3, 4, 0, 0]);
        let mut bias = vec![0; 16];
        bias[..2].copy_from_slice(&[-7, -72]);
        let conv = Conv {
            channels: 2,
            outputs: 2,
            kernel: 1,
            stride: 1,
            pad_value: x.zero,
            zero: 6,
            weights,
            bias,
            scale: vec![0.5; 16],
            activation: vec![],
        };
        let depth = Depthwise {
            stride: 2,
            input_zero: 6,
            zero: y.zero,
            weights: vec![1; 18],
            bias: vec![3, 4],
            scale: vec![0.125, 0.25],
        };
        let step = |inputs, op| Step {
            name: String::new(),
            inputs,
            op,
        };
        let model = Model::prepare(vec![
            step(vec![], Op::Input(vec![1, 2, 4, 4])),
            step(vec![0], Op::Quantize(x)),
            step(vec![1], Op::Transpose(vec![0, 2, 3, 1])),
            step(vec![2], Op::Conv(Box::new(conv))),
            step(vec![3], Op::Depthwise(Box::new(depth))),
            step(vec![4], Op::Upsample2x),
            step(vec![2, 5], Op::QuantAdd([x, y, x])),
            step(vec![6], Op::Transpose(vec![0, 3, 1, 2])),
            step(vec![7], Op::Dequantize(x)),
        ])?;
        let plan = Plan::from_int8(&model)?;
        let operand = |i: u32| &plan.operands[i as usize];
        let conv = plan.operations.iter().find(|op| op.code == 3).unwrap();
        let depth = plan.operations.iter().find(|op| op.code == 4).unwrap();
        assert_eq!(operand(conv.inputs[1]).data, [255, 2, 3, 4]);
        assert_eq!(
            operand(conv.inputs[2]).data,
            [3i32.to_le_bytes(), (-2i32).to_le_bytes()].concat()
        );
        assert_eq!(operand(depth.output).quant, Some(y));
        let unit = operand(conv.output).quant.unwrap().scale;
        let (axis, scales) = operand(conv.inputs[1]).channels.as_ref().unwrap();
        assert_eq!(*axis, 0);
        assert_eq!(x.scale * scales[1] / unit, 0.5);
        let (axis, scales) = operand(depth.inputs[1]).channels.as_ref().unwrap();
        assert_eq!(*axis, 3);
        assert_eq!(unit * scales[1] / y.scale, 0.25);
        Ok(())
    }

    #[test]
    fn arbitrary_gather_is_not_a_nearest_resize() {
        let mut plan = Plan::default();
        let src = plan.operand(5, &[1, 1, 2, 1], vec![]);
        plan.operands[src as usize].quant = Some(Quant { scale: 1., zero: 0 });
        let dims = [1, 2, 4, 1];
        assert!(plan.nearest(src, &dims, &[0, 0, 1, 1, 0, 0, 1, 1]).is_ok());
        assert!(plan.nearest(src, &dims, &[0, 0, 1, 1, 0, 1, 1, 1]).is_err());
    }
}
