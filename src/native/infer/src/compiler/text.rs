//! Bind the line recognizer twice at compile time. The changing axes of
//! views and full-range slices must follow the token count, even when that
//! count later happens to equal a fixed channel, batch or head dimension.
use super::{graph, lower};
use crate::{Model, op::Op};
use anyhow::{Context, Result, bail, ensure};
use onnx_rs::ast::{Dimension, TypeValue, ValueInfo};

pub(super) fn bind(boundary: &mut ValueInfo<'_>, dims: &[usize]) -> Result<()> {
    let Some(TypeValue::Tensor(t)) = boundary.r#type.as_mut().and_then(|v| v.value.as_mut()) else {
        bail!("expected tensor")
    };
    let axes = &mut t.shape.as_mut().context("missing image shape")?.dim;
    ensure!(axes.len() == dims.len(), "unexpected image rank");
    for (d, &value) in axes.iter_mut().zip(dims) {
        match d.value {
            Dimension::Param(_) => d.value = Dimension::Value(value as i64),
            Dimension::Value(n) => ensure!(n == value as i64, "incompatible OCR dimensions"),
        }
    }
    Ok(())
}

fn line(blob: &[u8], width: usize) -> Result<Model> {
    let mut g = graph(blob)?;
    ensure!(
        g.input.len() == 1 && g.output.len() == 1,
        "expected a single text line"
    );
    bind(&mut g.input[0], &[1, 3, 48, width])?;
    bind(&mut g.output[0], &[1, width.div_ceil(4) / 2, 18710])?;
    lower::reference(&g)
}

pub(super) fn recognizer(blob: &[u8]) -> Result<Model> {
    let mut a = line(blob, 152)?;
    let b = line(blob, 200)?;
    let tokens = (a.output_shape()[1], b.output_shape()[1]);
    ensure!(a.steps.len() == b.steps.len(), "shape-dependent text graph");
    for (step, other) in a.steps.iter_mut().zip(&b.steps) {
        let dims = match &mut step.op {
            Op::Reshape(to) | Op::Slice { dims: to, .. } => to,
            _ => continue,
        };
        let target = match &other.op {
            Op::Reshape(to) | Op::Slice { dims: to, .. } => to,
            _ => bail!("shape-dependent operation"),
        };
        ensure!(dims.len() == target.len(), "shape-dependent view rank");
        for (d, &next) in dims.iter_mut().zip(target) {
            if *d != next {
                ensure!((*d, next) == tokens, "unsupported token view");
                *d = 0;
            }
        }
    }
    a.steps[0].op = Op::TextLine(152);
    let mut result = Model::prepare(a.steps)?;
    result.replan(Op::TextLine(200))?;
    ensure!(
        result
            .shapes
            .iter()
            .zip(&b.shapes)
            .all(|(x, y)| x.dims == y.dims),
        "inconsistent text layout"
    );
    Ok(result)
}
