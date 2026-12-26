//! Recognize the centered two-pass LayerNorm exported by the OCR encoder.
use super::lower::Builder;
use super::node::Attributes;
use super::params::{dimensions, floats};
use crate::op::Op;
use anyhow::{Context, Result, ensure};
use onnx_rs::ast::Node;

impl<'a> Builder<'a> {
    pub(super) fn layer_norm(&mut self, nodes: &'a [Node<'a>]) -> Result<()> {
        let [
            mean,
            center,
            power,
            variance,
            add,
            root,
            divide,
            mul,
            shift,
            ..,
        ] = nodes
        else {
            anyhow::bail!("incomplete layer normalization")
        };
        let ops = [
            "ReduceMean",
            "Sub",
            "Pow",
            "ReduceMean",
            "Add",
            "Sqrt",
            "Div",
            "Mul",
            "Add",
        ];
        let lengths = [1, 2, 2, 1, 2, 1, 2, 2, 2];
        for ((n, op), len) in nodes.iter().zip(ops).zip(lengths) {
            ensure!(
                n.domain.is_empty()
                    && n.op_type.as_str() == op
                    && n.input.len() == len
                    && n.output.len() == 1,
                "expected {op} in layer normalization"
            );
        }
        let input = mean.input[0];
        let src = *self.ids.get(input).context("missing normalization input")?;
        let dims = &self.shapes[src].dims;
        let channels = *dims.last().context("missing normalization axis")?;
        for n in [mean, variance] {
            ensure!(
                n.list("axes") == Some(&[-1]) && n.int("keepdims", 1) == 1,
                "expected last-axis mean"
            );
        }
        ensure!(
            center.input == [input, mean.output[0]]
                && power.input[0] == center.output[0]
                && variance.input == power.output
                && add.input[0] == variance.output[0]
                && root.input == add.output
                && divide.input == [center.output[0], root.output[0]]
                && mul.input[0] == divide.output[0]
                && shift.input[0] == mul.output[0],
            "invalid layer normalization chain"
        );
        let param = |n: &Node<'_>| {
            self.weights
                .get(n.input[1])
                .copied()
                .context("missing normalization parameter")
        };
        let scalar = |n: &Node<'_>| -> Result<f32> {
            let t = param(n)?;
            let data = floats(t)?;
            ensure!(
                data.len() == 1 && t.dims().len() <= dims.len(),
                "expected scalar"
            );
            Ok(data[0])
        };
        let vector = |n: &Node<'_>| -> Result<Vec<f32>> {
            let t = param(n)?;
            ensure!(
                dimensions(t.dims())? == [channels],
                "expected channel vector"
            );
            Ok(floats(t)?.into_owned())
        };
        ensure!(scalar(power)? == 2., "expected squared deviations");
        let norm = Op::LayerNorm {
            epsilon: scalar(add)?,
            gain: vector(mul)?,
            bias: vector(shift)?,
        };
        self.emit(shift.output[0], vec![src], norm)?;
        Ok(())
    }
}
