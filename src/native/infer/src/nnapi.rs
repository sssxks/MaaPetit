//! Offline NNAPI tape. Operand and operation codes follow NeuralNetworksTypes.h.
use serde::{Deserialize, Serialize};

const MAGIC: &[u8] = b"PETIT-NN\x01";

#[derive(Serialize, Deserialize, Default)]
struct Plan {
    operands: Vec<Operand>,
    operations: Vec<Operation>,
}

#[derive(Serialize, Deserialize)]
struct Operand {
    kind: i32,
    dims: Vec<u32>,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
    // Only the legacy floating point plan is serialized. INT8 plans are
    // derived directly from the CPU artifact when the accelerator opens.
    #[cfg(any(target_os = "android", test))]
    #[serde(skip)]
    quant: Option<crate::op::Quant>,
    #[cfg(any(target_os = "android", test))]
    #[serde(skip)]
    channels: Option<(u32, Vec<f32>)>,
}

#[derive(Serialize, Deserialize)]
struct Operation {
    code: i32,
    inputs: Vec<u32>,
    output: u32,
}

#[cfg(target_os = "android")]
mod runtime;
#[cfg(target_os = "android")]
pub use runtime::{AcceleratedDetector, Accelerator, DeviceTiming};

#[cfg(feature = "compiler")]
pub(crate) fn encode(model: crate::Model) -> anyhow::Result<Vec<u8>> {
    use crate::{
        compiler::{Activation, Reference},
        op::{Binary, Op},
    };
    use anyhow::{bail, ensure};
    ensure!(
        model.input_shape() == model.output_shape(),
        "expected same-size image logits"
    );
    let mut plan = Plan::default();
    let mut ids = Vec::<u32>::new();
    for (step, shape) in model.steps.iter().zip(&model.shapes) {
        let [n, c, h, w] = shape.dims[..] else {
            bail!("expected NCHW at {}", step.name)
        };
        let dims = [n, h, w, c];
        let mut args: Vec<_> = step.inputs.iter().map(|&i| ids[i]).collect();
        let code = match &step.op {
            Op::Input(_) => {
                args.push(plan.tensor(&[n, c, h, w], &[]));
                args.push(plan.permutation([0, 2, 3, 1]));
                37
            }
            Op::Constant { data, .. } => {
                ensure!(h == 1 && w == 1, "expected channel constants");
                ids.push(plan.tensor(&dims, data));
                continue;
            }
            Op::Calibration(layer) => match layer.as_ref() {
                Reference::Conv(f) => {
                    let [ky, kx] = f.size;
                    let [sy, sx] = f.stride;
                    let (o, i) = if f.depthwise {
                        (1, f.outputs)
                    } else {
                        (f.outputs, f.channels)
                    };
                    // OIHW -> OHWI, or [C,1,H,W] -> [1,H,W,C] for depthwise.
                    let mut weights = Vec::with_capacity(f.weights.len());
                    for block in f.weights.chunks_exact(i * ky * kx) {
                        for tap in 0..ky * kx {
                            weights.extend(block[tap..].iter().step_by(ky * kx).copied());
                        }
                    }
                    args.push(plan.tensor(&[o, ky, kx, i], &weights));
                    args.push(plan.tensor(&[f.outputs], &f.bias));
                    plan.conv_params(&mut args, [ky, kx], [sy, sx], f.depthwise)
                }
                Reference::Activate(Activation::Clip(v)) if *v == 6. => 21,
                Reference::Activate(Activation::Clip(v)) if *v == f32::INFINITY => 19,
                _ => bail!("unsupported NNAPI layer {}", step.name),
            },
            Op::Binary(op) => {
                args.push(plan.int(0));
                match op {
                    Binary::Add => 0,
                    Binary::Sub => 36,
                    Binary::Div => 30,
                    Binary::Mul => 18,
                }
            }
            Op::Resize { width, height } => {
                plan.resize_params(&mut args, *height, *width);
                23
            }
            _ => bail!("unsupported NNAPI operation {}", step.name),
        };
        ids.push(plan.emit(code, args, &dims));
    }
    let perm = plan.permutation([0, 3, 1, 2]);
    plan.emit(37, vec![*ids.last().unwrap(), perm], model.output_shape());
    let mut bytes = MAGIC.to_vec();
    bytes.extend(postcard::to_stdvec(&plan)?);
    Ok(bytes)
}

#[cfg(any(target_os = "android", test))]
mod int8;
#[cfg(any(target_os = "android", test))]
mod partition;

impl Plan {
    fn conv_params(
        &mut self,
        args: &mut Vec<u32>,
        [ky, kx]: [usize; 2],
        [sy, sx]: [usize; 2],
        depthwise: bool,
    ) -> i32 {
        for v in [kx / 2, kx / 2, ky / 2, ky / 2, sx, sy] {
            args.push(self.int(v));
        }
        if depthwise {
            args.push(self.int(1));
        }
        args.push(self.int(0));
        if depthwise { 4 } else { 3 }
    }
    fn resize_params(&mut self, args: &mut Vec<u32>, height: usize, width: usize) {
        args.push(self.int(width));
        args.push(self.int(height));
        // NHWC, align_corners=false, half_pixel_centers=true (API 30).
        for b in [0, 0, 1] {
            args.push(self.operand(6, &[], vec![b]));
        }
    }

    fn operand(&mut self, kind: i32, dims: &[usize], data: Vec<u8>) -> u32 {
        let id = self.operands.len() as u32;
        self.operands.push(Operand {
            kind,
            dims: dims.iter().map(|&d| d as u32).collect(),
            data,
            #[cfg(any(target_os = "android", test))]
            quant: None,
            #[cfg(any(target_os = "android", test))]
            channels: None,
        });
        id
    }
    fn tensor(&mut self, dims: &[usize], data: &[f32]) -> u32 {
        self.operand(3, dims, data.iter().flat_map(|v| v.to_le_bytes()).collect())
    }
    fn int(&mut self, v: usize) -> u32 {
        self.operand(1, &[], (v as i32).to_le_bytes().to_vec())
    }
    fn permutation(&mut self, perm: [i32; 4]) -> u32 {
        self.operand(
            4,
            &[4],
            perm.into_iter().flat_map(i32::to_le_bytes).collect(),
        )
    }
    fn emit(&mut self, code: i32, inputs: Vec<u32>, dims: &[usize]) -> u32 {
        let output = self.tensor(dims, &[]);
        self.operations.push(Operation {
            code,
            inputs,
            output,
        });
        output
    }
}
