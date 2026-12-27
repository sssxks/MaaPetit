mod calibration;
pub use calibration::Calibrator;
mod fold;
mod lower;
mod node;
mod norm;
mod optimize;
mod params;
mod quantize;
mod reference;
mod search;
mod text;
pub(crate) use reference::{Activation, Reference};

/// Lower a floating point image model to an Android accelerator plan.
pub fn compile_nnapi(blob: &[u8]) -> anyhow::Result<Vec<u8>> {
    crate::nnapi::encode(lower::reference(&graph(blob)?)?)
}

/// Compile a static, channels-last INT8 graph into a portable execution plan.
pub fn compile(blob: &[u8]) -> anyhow::Result<crate::Model> {
    lower::lower(&graph(blob)?)
}

use anyhow::{Context, Result, ensure};
use onnx_rs::ast::{Dimension, Graph, TypeValue, ValueInfo};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

fn graph(blob: &[u8]) -> Result<Graph<'_>> {
    let model = onnx_rs::parse(blob).context("decoding ONNX")?;
    let graph = model.graph.context("missing ONNX graph")?;
    let mut known = HashSet::new();
    for value in &graph.input {
        ensure!(known.insert(value.name), "duplicate input {}", value.name);
    }
    for param in &graph.initializer {
        known.insert(param.name());
    }
    for node in &graph.node {
        for &key in &node.input {
            ensure!(
                key.is_empty() || known.contains(key),
                "unknown input {key} at {}",
                node.name
            );
        }
        for &name in &node.output {
            ensure!(
                name.is_empty() || known.insert(name),
                "duplicate value {name}"
            );
        }
    }
    for value in &graph.output {
        ensure!(known.contains(value.name), "missing output {}", value.name);
    }
    Ok(graph)
}

fn describe(value: &ValueInfo<'_>) -> Result<String> {
    let Some(TypeValue::Tensor(t)) = value.r#type.as_ref().and_then(|t| t.value.as_ref()) else {
        anyhow::bail!("expected tensor {}", value.name);
    };
    let dims = t
        .shape
        .as_ref()
        .context("missing tensor shape")?
        .dim
        .iter()
        .map(|d| match d.value {
            Dimension::Value(n) => n.to_string(),
            Dimension::Param(s) => s.to_owned(),
        })
        .collect::<Vec<_>>();
    Ok(format!(
        "{} {:?} [{}]",
        value.name,
        t.elem_type,
        dims.join(", ")
    ))
}

/// Inventory the graph before selecting kernels. Dynamic dimensions are retained here.
pub fn inspect(blob: &[u8]) -> Result<String> {
    let graph = graph(blob)?;
    let mut report = format!(
        "{} nodes, {} initializers\n",
        graph.node.len(),
        graph.initializer.len()
    );
    for (role, values) in [("input", &graph.input), ("output", &graph.output)] {
        for v in values {
            writeln!(&mut report, "{role}: {}", describe(v)?)?;
        }
    }
    let mut counts = BTreeMap::new();
    for n in &graph.node {
        *counts.entry((n.domain, n.op_type.as_str())).or_insert(0u32) += 1;
    }
    for ((domain, name), count) in counts {
        let prefix = if domain.is_empty() { "" } else { "." };
        writeln!(&mut report, "{count:4} {domain}{prefix}{name}")?;
    }
    Ok(report)
}
