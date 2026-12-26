use super::node::{Attributes, axis, reshape};
use super::params::{Params, Weights, dimensions, remap};
use super::reference::{Activation, Reference};
use crate::Model;
use crate::op::{Binary, Op, Step};
use crate::shape::{self, Shape};
use anyhow::{Context, Result, bail, ensure};
use onnx_rs::ast::{DataType, Dimension, Graph, Node, TypeValue, ValueInfo};
use std::collections::HashMap;

fn float_shape(value: &ValueInfo<'_>) -> Result<Vec<usize>> {
    let Some(TypeValue::Tensor(t)) = value.r#type.as_ref().and_then(|t| t.value.as_ref()) else {
        bail!("expected tensor")
    };
    ensure!(t.elem_type == DataType::Float, "expected float32 boundary");
    t.shape
        .as_ref()
        .context("missing shape")?
        .dim
        .iter()
        .map(|d| match d.value {
            Dimension::Value(n) => Ok(usize::try_from(n)?),
            Dimension::Param(name) => bail!("dynamic dimension {name}"),
        })
        .collect()
}

pub(super) struct Builder<'a> {
    pub(super) integers: HashMap<&'a str, Vec<i64>>,
    pub(super) weights: Weights<'a>,
    pub(super) ids: HashMap<&'a str, usize>,
    pub(super) shapes: Vec<Shape>,
    steps: Vec<Step>,
}

pub(super) fn lower(graph: &Graph<'_>) -> Result<Model> {
    let b = parse(graph, false)?;
    ensure!(
        !b.steps.iter().any(|s| matches!(s.op, Op::Calibration(_))),
        "floating point CNN requires calibration; use petitc quantize"
    );
    Model::prepare(super::optimize::optimize(b.steps, &b.shapes))
}

// Paddle exports exact GELU as x * (1 + erf(x / sqrt(2))) * 0.5.
// Check the full use chain, including the shared x, before making one LUT.
fn gelu_source(steps: &[Step], end: usize) -> Option<usize> {
    let scalar = |id: usize, value| matches!(&steps[id].op,Op::Constant{data,..} if *data==[value]);
    let &[product, half] = steps[end].inputs.as_slice() else {
        return None;
    };
    if !scalar(half, 0.5) || !matches!(steps[product].op, Op::Binary(Binary::Mul)) {
        return None;
    }
    let [x, add] = steps[product].inputs[..] else {
        return None;
    };
    if !matches!(steps[add].op, Op::Binary(Binary::Add)) {
        return None;
    }
    let [erf, one] = steps[add].inputs[..] else {
        return None;
    };
    if !scalar(one, 1.)
        || !matches!(&steps[erf].op,Op::Calibration(a) if matches!(**a, Reference::Activate(Activation::Erf)))
    {
        return None;
    }
    let div = steps[erf].inputs[0];
    if !matches!(steps[div].op, Op::Binary(Binary::Div)) {
        return None;
    }
    let [input, root] = steps[div].inputs[..] else {
        return None;
    };
    (input == x && scalar(root, std::f32::consts::SQRT_2)).then_some(x)
}

pub(super) fn reference(graph: &Graph<'_>) -> Result<Model> {
    let b = parse(graph, true)?;
    ensure!(
        b.shapes.iter().all(|s| s.kind == shape::Kind::Float),
        "calibration expects a floating point network"
    );
    let mut steps = b.steps;
    // Compact away only intermediates with no other consumers.
    for i in 1..steps.len() {
        if !matches!(steps[i].op, Op::Binary(Binary::Mul)) || b.shapes[i].dims.len() != 4 {
            continue;
        }
        let (a, b) = (steps[i].inputs[0], steps[i].inputs[1]);
        // The tape is topologically ordered, so the sigmoid must follow x.
        let (src, gate) = (a.min(b), a.max(b));
        if matches!(steps[gate].op, Op::Sigmoid) && steps[gate].inputs == [src] {
            steps[i].inputs = vec![src];
            steps[i].op = Op::Calibration(Box::new(Reference::Activate(Activation::Silu)));
        } else if let Some(x) = gelu_source(&steps, i) {
            steps[i].inputs = vec![x];
            steps[i].op = Op::Calibration(Box::new(Reference::Activate(Activation::Gelu)));
        }
    }
    Model::prepare(super::optimize::compact(steps))
}

fn parse<'a>(graph: &'a Graph<'a>, calibrating: bool) -> Result<Builder<'a>> {
    let ([input], [output]) = (graph.input.as_slice(), graph.output.as_slice()) else {
        bail!("expected one input and one output")
    };
    let mut b = Builder {
        integers: HashMap::new(),
        weights: graph.initializer.iter().map(|t| (t.name(), t)).collect(),
        ids: HashMap::new(),
        shapes: Vec::new(),
        steps: Vec::new(),
    };
    // An FP16 export may preserve the public FP32 interface with two
    // casts. Calibrate its stored half-precision weights in FP32. Never
    // erase arbitrary casts inside the network or a pre-quantized model.
    let cast = |n: &Node<'_>, to| {
        n.domain.is_empty() && n.op_type.as_str() == "Cast" && n.int("to", 0) == to
    };
    let (nodes, source, target) = match graph.node.as_slice() {
        [first, body @ .., last]
            if calibrating
                && cast(first, 10)
                && cast(last, 1)
                && first.input == [input.name]
                && first.output.len() == 1
                && last.input.len() == 1
                && last.output == [output.name] =>
        {
            (body, first.output[0], last.input[0])
        }
        nodes => (nodes, input.name, output.name),
    };
    b.emit(source, vec![], Op::Input(float_shape(input)?))?;
    let mut rest = nodes;
    while let Some((n, tail)) = rest.split_first() {
        if n.domain.is_empty()
            && n.op_type.as_str() == "ReduceMean"
            && n.list("axes") == Some(&[-1])
        {
            b.layer_norm(rest)
                .with_context(|| format!("normalization at {}", n.name))?;
            rest = &rest[9..];
        } else {
            b.lower(n)
                .with_context(|| format!("{} {}.{}", n.name, n.domain, n.op_type.as_str()))?;
            rest = tail;
        }
    }
    ensure!(
        b.ids.get(target) == Some(&(b.steps.len() - 1)),
        "expected graph output at end of tape"
    );
    ensure!(
        b.shapes.last().unwrap().dims == float_shape(output)?,
        "model output shape mismatch"
    );
    Ok(b)
}

impl<'a> Builder<'a> {
    pub(super) fn emit(&mut self, name: &'a str, inputs: Vec<usize>, op: Op) -> Result<usize> {
        let id = self.steps.len();
        let step = Step {
            name: name.to_owned(),
            inputs,
            op,
        };
        let shape = shape::infer(&step, &self.shapes)?;
        self.shapes.push(shape);
        self.steps.push(step);
        self.ids.insert(name, id);
        Ok(id)
    }

    fn value(&mut self, key: &'a str) -> Result<usize> {
        if let Some(&id) = self.ids.get(key) {
            return Ok(id);
        }
        let t = self
            .weights
            .get(key)
            .with_context(|| format!("unknown value {key}"))?;
        self.emit(
            key,
            vec![],
            Op::Constant {
                dims: dimensions(t.dims())?,
                data: super::params::floats(t)?.into_owned(),
            },
        )
    }

    fn lower(&mut self, n: &'a Node<'a>) -> Result<()> {
        if self.fold(n)? {
            return Ok(());
        }
        let op = n.op_type.as_str();
        let key = (n.domain, op);
        let input_slots: Vec<usize> = match key {
            ("", "Concat") => (0..n.input.len()).collect(),
            ("", "Add" | "Sub" | "Mul" | "Div" | "MatMul") => vec![0, 1],
            ("com.microsoft", "QLinearAdd") => vec![0, 3],
            ("com.microsoft", "QLinearConcat") => {
                ensure!(
                    n.input.len() >= 5 && (n.input.len() - 2).is_multiple_of(3),
                    "invalid concat"
                );
                (2..n.input.len()).step_by(3).collect()
            }
            _ => vec![0],
        };
        let inputs = input_slots
            .iter()
            .map(|&i| self.value(n.input.get(i).context("missing operand")?))
            .collect::<Result<Vec<_>>>()?;
        ensure!(!inputs.is_empty(), "empty inputs");
        let dims = &self.shapes[inputs[0]].dims;
        let rank = dims.len();
        let axis_of = |default| axis(n.int("axis", default), rank);
        let p = Params {
            node: n,
            weights: &self.weights,
            integers: &self.integers,
        };
        if key == ("", "Split") {
            let axis = axis_of(0)?;
            let lengths = if let Some(d) = n.list("split") {
                dimensions(d)?
            } else {
                dimensions(&p.ints(1)?)?
            };
            let dims = dims.clone();
            ensure!(lengths.len() == n.output.len(), "split outputs");
            let mut offset = 0;
            for (&name, len) in n.output.iter().zip(lengths) {
                let mut start = vec![0; rank];
                start[axis] = offset;
                let mut to = dims.clone();
                to[axis] = len;
                self.emit(name, inputs.clone(), Op::Slice { start, dims: to })?;
                offset += len;
            }
            ensure!(offset == dims[axis], "incomplete split");
            return Ok(());
        }
        let &[name] = n.output.as_slice() else {
            bail!("expected one output")
        };
        if matches!(key, ("", "Add" | "BatchNormalization"))
            && let Op::Calibration(layer) = &self.steps[inputs[0]].op
            && let Reference::Conv(filter) = &**layer
        {
            let folded = if op == "BatchNormalization" {
                Some(p.normalized(filter)?)
            } else if let Op::Constant { dims, data } = &self.steps[inputs[1]].op
                && *dims == [1, filter.outputs, 1, 1]
            {
                let mut f = filter.clone();
                for (bias, &value) in f.bias.iter_mut().zip(data) {
                    *bias += value;
                }
                Some(f)
            } else {
                None
            };
            if let Some(f) = folded {
                let src = self.steps[inputs[0]].inputs.clone();
                self.emit(name, src, Op::Calibration(Box::new(Reference::Conv(f))))?;
                return Ok(());
            }
        }
        if key == ("", "Gemm") {
            let f = p.dense()?;
            ensure!(*dims == [1, f.channels], "expected a single feature vector");
            let (channels, outputs) = (f.channels, f.outputs);
            // Lower the affine head to a 1x1 convolution. Bypass the
            // exporter's flatten when pooling already produced 1x1.
            let src = inputs[0];
            let image = match self.steps[src].op {
                Op::Reshape(_)
                    if self.shapes[self.steps[src].inputs[0]].dims == [1, channels, 1, 1] =>
                {
                    self.steps[src].inputs[0]
                }
                _ => self.emit(name, inputs, Op::Reshape(vec![1, channels, 1, 1]))?,
            };
            let logits = self.emit(
                name,
                vec![image],
                Op::Calibration(Box::new(Reference::Conv(f))),
            )?;
            self.emit(name, vec![logits], Op::Reshape(vec![1, outputs]))?;
            return Ok(());
        }
        let command = match key {
            ("", "Erf") => Op::Calibration(Box::new(Reference::Activate(Activation::Erf))),
            ("", "HardSigmoid") => {
                let (alpha, beta) = (n.float("alpha", 0.2), n.float("beta", 0.5));
                ensure!(
                    alpha.is_finite() && beta.is_finite(),
                    "invalid hard sigmoid"
                );
                Op::Calibration(Box::new(Reference::Activate(Activation::HardSigmoid {
                    alpha,
                    beta,
                })))
            }
            ("", "Conv") => Op::Calibration(Box::new(Reference::Conv(p.filter()?))),
            ("", "Relu") => Op::Calibration(Box::new(Reference::Activate(Activation::Clip(
                f32::INFINITY,
            )))),
            ("", "Clip") => {
                let a = p.floats(1)?;
                let b = p.floats(2)?;
                ensure!(
                    *a == [0.] && b.len() == 1 && b[0] > 0.,
                    "expected clipped ReLU"
                );
                Op::Calibration(Box::new(Reference::Activate(Activation::Clip(b[0]))))
            }
            ("", "QuantizeLinear") => Op::Quantize(p.quant(1)?),
            ("", "DequantizeLinear") => Op::Dequantize(p.quant(1)?),
            ("com.microsoft", "QLinearConv") => Op::Conv(Box::new(p.conv()?)),
            ("petit", "Lookup") => Op::Lookup(p.bytes(1, DataType::Uint8)?.into_owned()),
            ("com.microsoft", "QLinearAdd") => {
                Op::QuantAdd([p.quant(1)?, p.quant(4)?, p.quant(6)?])
            }
            ("", "ReduceMean")
                if rank == 4 && n.list("axes") == Some(&[2, 3]) && n.int("keepdims", 1) == 1 =>
            {
                Op::Calibration(Box::new(Reference::GlobalMean))
            }
            ("", "AveragePool")
                if n.list("kernel_shape") == Some(&[3, 2])
                    && n.list("strides") == Some(&[3, 2]) =>
            {
                ensure!(
                    n.list("pads").unwrap_or(&[0; 4]) == [0; 4]
                        && n.int("ceil_mode", 0) == 0
                        && n.list("dilations").is_none_or(|d| d == [1, 1])
                        && n.string("auto_pad", b"NOTSET") == b"NOTSET",
                    "unsupported 3x2 mean pool geometry"
                );
                Op::Calibration(Box::new(Reference::Mean3x2))
            }
            ("", "AveragePool") | ("", "GlobalAveragePool") => {
                ensure!(rank == 4, "expected NCHW pooling input");
                if op == "AveragePool" {
                    ensure!(
                        n.list("kernel_shape") == Some(&[dims[2] as i64, dims[3] as i64])
                            && n.list("pads").unwrap_or(&[0; 4]) == [0; 4]
                            && n.int("ceil_mode", 0) == 0
                            && n.list("strides")
                                .is_none_or(|s| s.len() == 2 && s.iter().all(|&v| v > 0))
                            && n.list("dilations").is_none_or(|d| d == [1, 1])
                            && n.string("auto_pad", b"NOTSET") == b"NOTSET",
                        "expected unpadded global average"
                    );
                }
                Op::Calibration(Box::new(Reference::GlobalMean))
            }
            ("", "MaxPool") if n.list("kernel_shape") == Some(&[2, 2]) => {
                ensure!(
                    n.list("pads").unwrap_or(&[0; 4]) == [0; 4]
                        && n.int("ceil_mode", 0) == 0
                        && n.list("dilations").is_none_or(|d| d == [1, 1]),
                    "unsupported 2x2 max pooling"
                );
                let pool = match (
                    n.list("strides").unwrap_or(&[1, 1]),
                    n.string("auto_pad", b"NOTSET"),
                ) {
                    ([2, 2], b"NOTSET") => Reference::MaxPool2,
                    ([1, 1], b"SAME_UPPER") if n.list("pads").is_none() => {
                        Reference::MaxPoolSame(2)
                    }
                    _ => bail!("unsupported 2x2 max pooling geometry"),
                };
                Op::Calibration(Box::new(pool))
            }
            ("", "MaxPool") | ("com.microsoft", "NhwcMaxPool") => {
                ensure!(
                    n.list("kernel_shape") == Some(&[5, 5])
                        && n.list("pads") == Some(&[2, 2, 2, 2])
                        && n.list("strides").is_none_or(|d| d == [1, 1])
                        && n.list("dilations").is_none_or(|d| d == [1, 1])
                        && n.int("ceil_mode", 0) == 0
                        && n.string("auto_pad", b"NOTSET") == b"NOTSET",
                    "expected 5x5 same max pool"
                );
                if n.domain.is_empty() {
                    Op::Calibration(Box::new(Reference::MaxPoolSame(5)))
                } else {
                    Op::MaxPool { size: 5 }
                }
            }
            ("com.microsoft", "QLinearConcat") => {
                let out = p.quant(0)?;
                let tables = input_slots
                    .iter()
                    .map(|&i| Ok(remap(p.quant(i + 1)?, out)))
                    .collect::<Result<_>>()?;
                Op::Concat {
                    axis: axis_of(0)?,
                    tables,
                }
            }
            ("", "Concat") => Op::Concat {
                axis: axis_of(0)?,
                tables: vec![],
            },
            ("", "MatMul") => Op::MatMul,
            ("", "Squeeze") => {
                let axes = if n.input.len() == 2 {
                    p.ints(1)?.into_owned()
                } else {
                    n.list("axes").context("expected squeeze axes")?.to_vec()
                };
                let mut keep = vec![true; rank];
                for a in axes {
                    let index = axis(a, rank)?;
                    ensure!(dims[index] == 1 && keep[index], "invalid squeeze axis");
                    keep[index] = false;
                }
                Op::Reshape(
                    dims.iter()
                        .copied()
                        .zip(keep)
                        .filter_map(|(v, k)| k.then_some(v))
                        .collect(),
                )
            }
            ("", "Reshape") => Op::Reshape(reshape(dims, &p.ints(1)?)?),
            ("", "Transpose") => {
                Op::Transpose(dimensions(n.list("perm").context("missing permutation")?)?)
            }
            ("", "Gather") => {
                ensure!(axis_of(0)? == 0, "only row gather supported");
                Op::GatherRows {
                    dims: dimensions(p.get(1)?.dims())?,
                    indices: dimensions(&p.ints(1)?)?,
                }
            }
            ("", "Slice") => {
                ensure!(
                    n.input.len() == 4
                        || (n.input.len() == 5 && p.ints(4)?.iter().all(|&d| d == 1)),
                    "expected static unit slice"
                );
                let (starts, ends, axes) = (p.ints(1)?, p.ints(2)?, p.ints(3)?);
                ensure!(
                    starts.len() == axes.len() && ends.len() == axes.len(),
                    "invalid slice indices"
                );
                let mut start = vec![0; rank];
                let mut to = dims.clone();
                for i in 0..axes.len() {
                    let d = axis(axes[i], rank)?;
                    start[d] = usize::try_from(starts[i])?;
                    to[d] = usize::try_from(ends[i])?
                        .min(dims[d])
                        .checked_sub(start[d])
                        .context("reversed slice")?;
                    ensure!(to[d] > 0, "empty slice");
                }
                Op::Slice { start, dims: to }
            }
            ("", "Resize") => {
                let sizes = if n.input.get(3).is_some_and(|s| !s.is_empty()) {
                    dimensions(&p.ints(3)?)?
                } else {
                    let scales = p.floats(2)?;
                    ensure!(
                        rank == 4
                            && scales.len() == 4
                            && scales[..2] == [1., 1.]
                            && scales[2..]
                                .iter()
                                .all(|s| s.fract() == 0. && (1. ..=16.).contains(s)),
                        "expected integer spatial scaling"
                    );
                    dims.iter()
                        .zip(&*scales)
                        .map(|(n, s)| n * (*s as usize))
                        .collect()
                };
                if n.string("mode", b"nearest") == b"nearest" {
                    ensure!(
                        rank == 4
                            && sizes == [1, dims[1], dims[2] * 2, dims[3] * 2]
                            && n.string("coordinate_transformation_mode", b"half_pixel")
                                == b"asymmetric"
                            && n.string("nearest_mode", b"round_prefer_floor") == b"floor",
                        "expected nearest 2x"
                    );
                    self.emit(
                        name,
                        inputs,
                        Op::Calibration(Box::new(Reference::Nearest2x)),
                    )?;
                    return Ok(());
                }
                ensure!(
                    rank == 4
                        && sizes.len() == 4
                        && sizes[..2] == dims[..2]
                        && n.string("mode", b"nearest") == b"linear"
                        && n.string("coordinate_transformation_mode", b"half_pixel")
                            == b"half_pixel"
                        && n.int("exclude_outside", 0) == 0
                        && n.int("antialias", 0) == 0,
                    "expected half-pixel bilinear resize"
                );
                Op::Resize {
                    height: sizes[2],
                    width: sizes[3],
                }
            }
            ("", "Pad") => {
                let pads = dimensions(&p.ints(1)?)?;
                ensure!(
                    rank > 0
                        && n.input.len() == 2
                        && n.string("mode", b"constant") == b"constant"
                        && pads.len() == 2 * rank
                        && pads[..2 * rank - 1].iter().all(|&v| v == 0),
                    "expected trailing zero pad"
                );
                Op::PadLast(pads[2 * rank - 1])
            }
            ("", "Softmax") => Op::Softmax(axis_of(-1)?),
            ("", "Sigmoid") => Op::Sigmoid,
            ("", "Add") => Op::Binary(Binary::Add),
            ("", "Sub") => Op::Binary(Binary::Sub),
            ("", "Div") => Op::Binary(Binary::Div),
            ("", "Mul") => Op::Binary(Binary::Mul),
            _ => bail!("unsupported operation {}.{op}", n.domain),
        };
        self.emit(name, inputs, command)?;
        Ok(())
    }
}
