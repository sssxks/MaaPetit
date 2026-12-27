//! Run the convolution subgraph on the accelerator. Keep the original tape
//! and its storage plan for the detector head and for CPU fallback.
use super::Plan;
use crate::{
    Model, Session,
    op::{Op, Quant},
    shape::Kind,
};
use anyhow::{Result, ensure};

pub(super) struct Partition {
    pub(super) outputs: Vec<u32>,
    // Tape step, and for imported values, the output buffer supplying it.
    schedule: Vec<(usize, Option<usize>)>,
}

impl Partition {
    pub(super) fn detector(model: &Model, relaxed: bool) -> Result<(Plan, Self)> {
        ensure!(
            !model.calibration.is_empty(),
            "detector requires calibration"
        );
        // The input is already quantized and interleaved. On a failed
        // submission the exact same bytes must also be a valid CPU input.
        let [_, quant, layout, rest @ ..] = model.steps.as_slice() else {
            anyhow::bail!("missing image input")
        };
        let Op::Quantize(unit) = quant.op else {
            anyhow::bail!("expected image quantization")
        };
        ensure!(
            unit == Quant {
                scale: 1. / 255.,
                zero: 0
            } && layout.inputs == [1]
                && matches!(&layout.op, Op::Transpose(p) if p.as_slice()==[0,2,3,1])
                && rest.iter().all(|s| s.inputs.iter().all(|&i| i >= 2)),
            "expected interleaved byte input"
        );
        let mut device = vec![false; model.steps()];
        for (i, step) in model.steps.iter().enumerate().rev() {
            if device[i] || matches!(step.op, Op::Conv(_)) {
                device[i] = true;
                for &input in &step.inputs {
                    device[input] = true;
                }
            }
        }
        ensure!(
            device[0] && !device[model.steps() - 1],
            "expected detector head"
        );
        let (plan, ids) = Plan::lower(model, |i| device[i], Some(unit), relaxed)?;
        let partition = Self::boundary(model, &device, &ids)?;
        for &(i, slot) in &partition.schedule {
            if let Some(slot) = slot {
                let operand = &plan.operands[partition.outputs[slot] as usize];
                let dims = &model.shapes[i].dims;
                ensure!(
                    operand.kind == 5
                        && operand
                            .dims
                            .iter()
                            .map(|&n| n as usize)
                            .eq(dims.iter().copied()),
                    "detector output layout mismatch"
                );
            }
        }
        Ok((plan, partition))
    }

    fn boundary(model: &Model, device: &[bool], ids: &[u32]) -> Result<Self> {
        let mut export = vec![false; model.steps()];
        for (step, &on_device) in model.steps.iter().zip(device) {
            if !on_device {
                for &input in &step.inputs {
                    export[input] = device[input];
                }
            }
        }
        let mut outputs = Vec::new();
        let mut schedule = Vec::new();
        for (i, &on_device) in device.iter().enumerate() {
            if export[i] {
                ensure!(
                    model.shapes[i].kind == Kind::Byte,
                    "expected byte detector outputs"
                );
                schedule.push((i, Some(outputs.len())));
                outputs.push(ids[i]);
            } else if !on_device {
                schedule.push((i, None));
            }
        }
        ensure!(!outputs.is_empty(), "missing detector outputs");
        Ok(Self { outputs, schedule })
    }

    /// Skip the same two input operations on CPU as on the device.
    pub(super) fn retry<'a>(&self, session: &'a mut Session, input: &[u8]) -> &'a [f32] {
        let steps = session.model().steps();
        session.resume((2..steps).map(|i| (i, (i == 2).then_some(input))))
    }

    pub(super) fn decode<'a, 'b>(
        &self,
        session: &'a mut Session,
        output: impl Fn(usize) -> &'b [u8],
    ) -> &'a [f32] {
        // Import each tensor where its producer ran. The planner may reuse
        // that storage for another head before all outputs have been read.
        session.resume(
            self.schedule
                .iter()
                .map(|&(i, slot)| (i, slot.map(&output))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::Calibration,
        op::{Binary, Conv, Quant, Step},
    };

    #[test]
    fn interleaved_heads_reuse_the_arena_without_overwriting_each_other() -> Result<()> {
        let q = Quant {
            scale: 1. / 255.,
            zero: 0,
        };
        let conv = |factor: u8| {
            let mut weights = vec![0; 64];
            weights[0] = factor;
            Op::Conv(Box::new(Conv {
                channels: 1,
                outputs: 1,
                kernel: 1,
                stride: 1,
                pad_value: 0,
                zero: 0,
                weights,
                bias: vec![0; 16],
                scale: vec![1.; 16],
                activation: vec![],
            }))
        };
        let step = |inputs, op| Step {
            name: String::new(),
            inputs,
            op,
        };
        let mut model = Model::prepare(vec![
            step(vec![], Op::Input(vec![1, 1, 4, 4])),
            step(vec![0], Op::Quantize(q)),
            step(vec![1], Op::Transpose(vec![0, 2, 3, 1])),
            step(vec![2], conv(1)),
            step(vec![3], Op::Dequantize(q)),
            step(vec![2], conv(2)),
            step(vec![5], Op::Dequantize(q)),
            step(vec![4, 6], Op::Binary(Binary::Sub)),
        ])?;
        assert!(Partition::detector(&model, false).is_err());
        model.calibration = vec![Calibration::Implicit; model.steps()];
        for i in [3, 5] {
            model.calibration[i] = Calibration::Output(q);
        }
        let model = Model::load(&model.encode()?)?;
        let (_, partition) = Partition::detector(&model, false)?;
        assert_eq!(partition.outputs.len(), 2);
        assert_eq!(model.offsets[3], model.offsets[5]);
        let mut cpu = Session::new(model);
        cpu.input_mut().fill(4. / 255.);
        let expected = cpu.run().to_vec();
        assert_eq!(expected, [-4. / 255.; 16]);
        let heads = [[4; 16], [8; 16]];
        assert_eq!(partition.decode(&mut cpu, |i| &heads[i]), expected);
        cpu.input_mut().fill(8. / 255.);
        assert_eq!(cpu.run(), [-8. / 255.; 16]);
        assert_eq!(partition.retry(&mut cpu, &[4; 16]), expected);
        Ok(())
    }
}
