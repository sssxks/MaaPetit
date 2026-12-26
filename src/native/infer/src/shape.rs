use crate::op::{Op, Step};
use anyhow::{Context, Result, bail, ensure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Byte,
    Float,
}

#[derive(Clone, Debug)]
pub(crate) struct Shape {
    pub kind: Kind,
    pub dims: Vec<usize>,
}

pub(crate) fn elements(dims: &[usize]) -> Result<usize> {
    ensure!(dims.len() <= 8, "rank exceeds 8");
    let n = dims
        .iter()
        .try_fold(1usize, |a, b| a.checked_mul(*b))
        .context("shape overflow")?;
    ensure!(
        (1..=64 * 1024 * 1024).contains(&n),
        "invalid tensor size {dims:?}"
    );
    Ok(n)
}

impl Shape {
    pub fn len(&self) -> usize {
        self.dims.iter().product()
    }

    pub fn words(&self) -> usize {
        match self.kind {
            Kind::Float => self.len(),
            Kind::Byte => self.len().div_ceil(4),
        }
    }

    fn new(kind: Kind, dims: Vec<usize>) -> Result<Self> {
        elements(&dims)?;
        Ok(Self { kind, dims })
    }

    fn expect(&self, kind: Kind) -> Result<()> {
        ensure!(self.kind == kind, "expected {kind:?}, got {:?}", self.kind);
        Ok(())
    }
}

pub(crate) fn infer(step: &Step, values: &[Shape]) -> Result<Shape> {
    use Kind::*;
    use Op::*;
    let ids = &step.inputs;
    ensure!(
        ids.iter().all(|&i| i < values.len()),
        "forward or dangling reference"
    );
    match &step.op {
        TextLine(width) => {
            ensure!(
                values.is_empty() && ids.is_empty() && (8..=4096).contains(width),
                "invalid text line width"
            );
            return Shape::new(Float, vec![1, 3, 48, *width]);
        }
        Input(dims) => {
            ensure!(
                values.is_empty() && ids.is_empty(),
                "expected a single input at step 0"
            );
            return Shape::new(Float, dims.clone());
        }
        Constant { dims, data } => {
            ensure!(
                !values.is_empty() && ids.is_empty() && data.len() == elements(dims)?,
                "invalid constant"
            );
            return Shape::new(Float, dims.clone());
        }
        QuantAdd(_) | ChannelScale(_) | Binary(_) | MatMul => {
            ensure!(ids.len() == 2, "expected two inputs")
        }
        Concat { .. } | Distribution(_) => ensure!(!ids.is_empty(), "expected inputs"),
        _ => ensure!(ids.len() == 1, "expected one input"),
    }
    let x = &values[ids[0]];
    let dims = &x.dims;
    let rank = dims.len();
    match &step.op {
        Input(_) | TextLine(_) | Constant { .. } => unreachable!(),
        Quantize(q) => {
            q.validate()?;
            x.expect(Float)?;
            Shape::new(Byte, dims.clone())
        }
        Dequantize(q) => {
            q.validate()?;
            x.expect(Byte)?;
            Shape::new(Float, dims.clone())
        }
        Conv(c) => {
            c.validate()?;
            x.expect(Byte)?;
            ensure!(
                rank == 4 && dims[0] == 1 && dims[3] == c.channels,
                "expected NHWC input with {} channels, got {dims:?}",
                c.channels
            );
            Shape::new(
                Byte,
                vec![
                    1,
                    dims[1].div_ceil(c.stride),
                    dims[2].div_ceil(c.stride),
                    c.outputs,
                ],
            )
        }
        #[cfg(feature = "compiler")]
        Calibration(layer) => layer.shape(x),
        Upsample2x => {
            x.expect(Byte)?;
            ensure!(rank == 4 && dims[0] == 1, "expected NHWC");
            Shape::new(Byte, vec![1, dims[1] * 2, dims[2] * 2, dims[3]])
        }
        Depthwise(c) | SpatialDepthwise { filter: c, .. } => {
            x.expect(Byte)?;
            ensure!(rank == 4 && dims[0] == 1, "expected NHWC");
            let (taps, sx) = if let SpatialDepthwise {
                kernel, stride_x, ..
            } = &step.op
            {
                ensure!(
                    matches!(
                        (*kernel, c.stride, *stride_x),
                        ([3, 3], 2, 1) | ([1 | 7, 7], 1, 1)
                    ),
                    "invalid depthwise layout"
                );
                (kernel[0] * kernel[1], *stride_x)
            } else {
                (9, c.stride)
            };
            c.validate(dims[3], taps)?;
            Shape::new(
                Byte,
                vec![1, dims[1].div_ceil(c.stride), dims[2].div_ceil(sx), dims[3]],
            )
        }
        Distribution(p) => {
            ensure!(
                (1..=8).contains(&ids.len()) && ids.len() == p.levels.len(),
                "invalid distribution levels"
            );
            p.probability.validate()?;
            ensure!(
                p.scale.is_finite()
                    && p.scale > 0.
                    && p.bias.unsigned_abs() < i32::MAX as u32 - 16 * 128 * 255,
                "invalid projection"
            );
            let mut locations = 0;
            for (&src, &level) in ids.iter().zip(&p.levels) {
                level.validate()?;
                let s = &values[src];
                s.expect(Byte)?;
                ensure!(
                    matches!(s.dims[..], [1, _, _, 64]),
                    "expected packed distribution logits"
                );
                locations += s.len() / 64;
            }
            Shape::new(Byte, vec![1, 4, locations, 1])
        }
        Lookup(table) => {
            x.expect(Byte)?;
            ensure!(table.len() == 256, "lookup table size");
            Ok(x.clone())
        }
        ChannelScale(q) => {
            x.expect(Byte)?;
            let y = &values[ids[1]];
            y.expect(Byte)?;
            ensure!(
                rank == 4 && dims[0] == 1 && y.dims == [1, 1, 1, dims[3]],
                "invalid channel gate"
            );
            for v in q {
                v.validate()?;
            }
            Ok(x.clone())
        }
        QuantAdd(q) => {
            x.expect(Byte)?;
            let y = &values[ids[1]];
            y.expect(Byte)?;
            ensure!(x.dims == y.dims, "quantized residual shape mismatch");
            for v in q {
                v.validate()?;
            }
            Ok(x.clone())
        }
        Concat { axis, tables } => {
            ensure!(*axis < rank, "invalid concat axis");
            ensure!(
                tables.is_empty()
                    || (x.kind == Byte
                        && tables.len() == ids.len()
                        && tables.iter().all(|t| matches!(t.len(), 0 | 256))),
                "invalid concat tables"
            );
            let mut out = dims.clone();
            out[*axis] = 0;
            for &id in ids {
                let y = &values[id];
                y.expect(x.kind)?;
                ensure!(
                    y.dims.len() == rank
                        && dims
                            .iter()
                            .enumerate()
                            .all(|(d, n)| d == *axis || *n == y.dims[d]),
                    "concat shape mismatch"
                );
                out[*axis] = out[*axis]
                    .checked_add(y.dims[*axis])
                    .context("concat overflow")?;
            }
            Shape::new(x.kind, out)
        }
        MaxPool2x2 => {
            x.expect(Byte)?;
            let [1, h, w, c] = dims[..] else {
                bail!("expected NHWC max pool")
            };
            Shape::new(Byte, vec![1, h / 2, w / 2, c])
        }
        GlobalMean([a, b]) | Mean3x2([a, b]) => {
            x.expect(Byte)?;
            a.validate()?;
            b.validate()?;
            let [1, h, w, c] = dims[..] else {
                bail!("expected NHWC mean")
            };
            if matches!(step.op, Mean3x2(_)) {
                Shape::new(Byte, vec![1, h / 3, w / 2, c])
            } else {
                Shape::new(Byte, vec![1, 1, 1, c])
            }
        }
        MaxPool { size } => {
            x.expect(Byte)?;
            ensure!(
                rank == 4 && dims[0] == 1 && matches!(size, 2 | 5),
                "unsupported max pool"
            );
            Ok(x.clone())
        }
        Reshape(to) => {
            let mut target = to.clone();
            if let Some(axis) = target.iter().position(|&n| n == 0) {
                target[axis] = 1;
                target[axis] = x.len() / elements(&target)?;
            }
            ensure!(elements(&target)? == x.len(), "reshape changes size");
            Shape::new(x.kind, target)
        }
        Transpose(perm) => {
            let mut axes = perm.clone();
            axes.sort_unstable();
            ensure!(axes.iter().copied().eq(0..rank), "not a permutation");
            Shape::new(x.kind, perm.iter().map(|&d| dims[d]).collect())
        }
        GatherRows { dims: to, indices } => {
            ensure!(
                rank == 2 && elements(to)? == indices.len() && indices.iter().all(|&i| i < dims[0]),
                "invalid gather"
            );
            let mut out = to.clone();
            out.push(dims[1]);
            Shape::new(x.kind, out)
        }
        Slice { start, dims: to } => {
            ensure!(
                start.len() == rank && to.len() == rank,
                "invalid slice axes"
            );
            let mut target = to.clone();
            for (d, n) in target.iter_mut().enumerate() {
                if *n == 0 {
                    *n = dims[d];
                }
                ensure!(
                    start[d] <= dims[d] && *n <= dims[d] - start[d],
                    "slice out of range"
                );
            }
            Shape::new(x.kind, target)
        }
        Sample { rows, cols, quant } => {
            x.expect(Float)?;
            ensure!(
                rank == 4 && dims[..2] == [1, 3],
                "expected planar RGB image"
            );
            quant.validate()?;
            for (points, n) in [(rows, dims[2]), (cols, dims[3])] {
                ensure!(
                    points
                        .iter()
                        .all(|p| p.lo <= p.hi && p.hi < n && (0.0..=1.0).contains(&p.mix)),
                    "invalid sampling grid"
                );
            }
            Shape::new(Byte, vec![1, rows.len(), cols.len(), 3])
        }
        Resize { height, width } => {
            x.expect(Float)?;
            ensure!(rank == 4 && dims[0] == 1, "expected NCHW");
            Shape::new(Float, vec![1, dims[1], *height, *width])
        }
        PadLast(pad) => {
            let mut out = dims.clone();
            let end = out.last_mut().context("pad scalar")?;
            *end = end.checked_add(*pad).context("pad overflow")?;
            Shape::new(x.kind, out)
        }
        LayerNorm {
            epsilon,
            gain,
            bias,
        } => {
            x.expect(Float)?;
            ensure!(
                dims.last() == Some(&gain.len())
                    && gain.len() == bias.len()
                    && *epsilon > 0.
                    && epsilon.is_finite()
                    && gain.iter().chain(bias).all(|v| v.is_finite()),
                "invalid layer normalization"
            );
            Ok(x.clone())
        }
        Dense(c) => {
            x.expect(Float)?;
            c.validate_dense()?;
            ensure!(
                rank >= 2 && dims[rank - 1] == c.channels,
                "invalid dense features"
            );
            let mut out = dims.clone();
            out[rank - 1] = c.outputs;
            Shape::new(Float, out)
        }
        MatMul => {
            x.expect(Float)?;
            let rhs = &values[ids[1]];
            rhs.expect(Float)?;
            let d = &rhs.dims;
            ensure!(
                rank >= 2
                    && d.len() >= 2
                    && dims[rank - 1] == d[d.len() - 2]
                    && (d.len() == 2 || dims[..rank - 2] == d[..d.len() - 2]),
                "invalid batched matrix product"
            );
            let mut out = dims.clone();
            out[rank - 1] = d[d.len() - 1];
            Shape::new(Float, out)
        }
        Softmax(axis) => {
            x.expect(Float)?;
            ensure!(*axis < rank, "softmax axis");
            Ok(x.clone())
        }
        Sigmoid => {
            x.expect(Float)?;
            Ok(x.clone())
        }
        Binary(_) => {
            x.expect(Float)?;
            let y = &values[ids[1]];
            y.expect(Float)?;
            let mut out = vec![1; rank.max(y.dims.len())];
            for shape in [dims, &y.dims] {
                for (a, &b) in out.iter_mut().rev().zip(shape.iter().rev()) {
                    ensure!(*a == 1 || b == 1 || *a == b, "broadcast shape mismatch");
                    *a = (*a).max(b);
                }
            }
            Shape::new(Float, out)
        }
    }
}
