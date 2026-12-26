//! Compiler-only reference operations for range collection. These operations
//! cannot be serialized into a deployed model or run in the inference-only build.
use super::node::Attributes;
use super::params::{Params, dimensions};
use crate::shape::{Kind, Shape, elements};
use anyhow::{Context, Result, bail, ensure};

#[derive(Clone)]
pub(crate) struct Filter {
    pub outputs: usize,
    pub channels: usize,
    pub size: [usize; 2],
    pub stride: [usize; 2],
    pub depthwise: bool,
    pub weights: Vec<f32>,
    pub bias: Vec<f32>,
}

impl Params<'_> {
    /// Fold inference-only normalization into each output channel before
    /// range collection. Keep the original filter for any other consumers.
    pub(super) fn normalized(&self, src: &Filter) -> Result<Filter> {
        let eps = self.node.float("epsilon", 1e-5);
        ensure!(
            self.node.int("training_mode", 0) == 0
                && self.node.input.len() == 5
                && eps.is_finite()
                && eps >= 0.,
            "expected inference batch normalization"
        );
        for slot in 1..=4 {
            ensure!(
                dimensions(self.get(slot)?.dims())? == [src.outputs],
                "batch norm channel mismatch"
            );
        }
        let (gain, offset, mean, var) = (
            self.floats(1)?,
            self.floats(2)?,
            self.floats(3)?,
            self.floats(4)?,
        );
        let mut f = src.clone();
        let size = f.weights.len() / f.outputs;
        for (i, row) in f.weights.chunks_exact_mut(size).enumerate() {
            let scale = gain[i] / (var[i] + eps).sqrt();
            ensure!(scale.is_finite(), "invalid batch norm variance");
            f.bias[i] = (f.bias[i] - mean[i]) * scale + offset[i];
            for tap in row {
                *tap *= scale;
            }
        }
        Ok(f)
    }

    pub(super) fn dense(&self) -> Result<Filter> {
        let node = self.node;
        let [outputs, channels] = dimensions(self.get(1)?.dims())?[..] else {
            bail!("expected output-major matrix");
        };
        ensure!(
            node.int("transA", 0) == 0
                && node.int("transB", 0) == 1
                && node
                    .attribute
                    .iter()
                    .all(|a| !matches!(a.name, "alpha" | "beta") || a.f == 1.)
                && (1..=4096).contains(&outputs)
                && (1..=4096).contains(&channels)
                && node.input.len() == 3,
            "expected unscaled affine classifier"
        );
        ensure!(
            matches!(&dimensions(self.get(2)?.dims())?[..], [n] | [1,n] if *n == outputs),
            "invalid classifier bias"
        );
        let bias = self.floats(2)?.into_owned();
        ensure!(bias.len() == outputs, "invalid classifier bias");
        Ok(Filter {
            outputs,
            channels,
            size: [1; 2],
            stride: [1; 2],
            depthwise: false,
            weights: self.floats(1)?.into_owned(),
            bias,
        })
    }

    pub(super) fn filter(&self) -> Result<Filter> {
        let node = self.node;
        let shape = dimensions(self.get(1)?.dims())?;
        let [outputs, c, k, w] = shape[..] else {
            bail!("expected OIHW weights")
        };
        let groups = usize::try_from(node.int("group", 1))?;
        let channels = c.checked_mul(groups).context("channel overflow")?;
        let (py, px) = ((k / 2) as i64, (w / 2) as i64);
        let upper = k == 2
            && w == 2
            && groups == 1
            && node.string("auto_pad", b"NOTSET") == b"SAME_UPPER"
            && node.list("pads").is_none()
            && node.list("strides").unwrap_or(&[1, 1]) == [1, 1];
        let stride = node.list("strides").unwrap_or(&[1, 1]);
        ensure!(
            (1..=4096).contains(&outputs)
                && (1..=4096).contains(&channels)
                && (if groups == 1 {
                    w == k && (matches!(k, 1 | 3) || upper) && matches!(stride, [1, 1] | [2, 2])
                } else {
                    groups == outputs
                        && c == 1
                        && matches!(
                            (k, w, stride),
                            (3, 3, [1, 1] | [2, 2] | [2, 1]) | (1 | 7, 7, [1, 1])
                        )
                })
                && (upper
                    || (node.string("auto_pad", b"NOTSET") == b"NOTSET"
                        && node.list("pads").unwrap_or(&[0; 4]) == [py, px, py, px]))
                && node.list("dilations").is_none_or(|d| d == [1, 1])
                && node
                    .list("kernel_shape")
                    .is_none_or(|d| d == [k as i64, w as i64]),
            "unsupported convolution geometry"
        );
        let bias = if node.input.len() == 3 {
            self.floats(2)?.into_owned()
        } else {
            vec![0.; outputs]
        };
        ensure!(bias.len() == outputs, "expected per-channel bias");
        let weights = self.floats(1)?;
        // SAME_UPPER places the extra padding at the bottom and right.
        // Embed the four taps in the existing centered 3x3 kernel.
        let (size, weights) = if upper {
            let taps = weights
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[a, b, c, d]| [0., 0., 0., 0., a, b, 0., c, d])
                .collect();
            ([3; 2], taps)
        } else {
            ([k, w], weights.into_owned())
        };
        Ok(Filter {
            outputs,
            channels,
            size,
            stride: [stride[0] as usize, stride[1] as usize],
            depthwise: groups != 1,
            weights,
            bias,
        })
    }
}

pub(crate) enum Activation {
    HardSigmoid { alpha: f32, beta: f32 },
    Erf,
    Gelu,
    Clip(f32),
    Silu,
}

impl Activation {
    pub(super) fn apply(&self, a: f32) -> f32 {
        match self {
            Self::HardSigmoid { alpha, beta } => (a * alpha + beta).clamp(0., 1.),
            Self::Erf => libm::erff(a),
            Self::Gelu => a * (1. + libm::erff(a / std::f32::consts::SQRT_2)) * 0.5,
            Self::Silu => a * (1. / (1. + (-a).exp())),
            Self::Clip(max) => a.clamp(0., *max),
        }
    }
}

pub(crate) enum Reference {
    Conv(Filter),
    Activate(Activation),
    MaxPoolSame(usize),
    MaxPool2,
    GlobalMean,
    Mean3x2,
    Nearest2x,
}

impl Reference {
    pub(crate) fn shape(&self, input: &Shape) -> Result<Shape> {
        let [1, c, h, w] = input.dims[..] else {
            bail!("expected single-image NCHW input")
        };
        ensure!(
            input.kind == Kind::Float,
            "expected float calibration input"
        );
        let dims = match self {
            Self::Conv(f) => {
                ensure!(c == f.channels, "convolution channel mismatch");
                let (oh, ow) = (h.div_ceil(f.stride[0]), w.div_ceil(f.stride[1]));
                if !f.depthwise {
                    elements(&[c, f.size[0], f.size[1], oh, ow])?;
                }
                vec![1, f.outputs, oh, ow]
            }
            Self::Activate(_) | Self::MaxPoolSame(_) => input.dims.clone(),
            Self::MaxPool2 => vec![1, c, h / 2, w / 2],
            Self::GlobalMean => vec![1, c, 1, 1],
            Self::Mean3x2 => vec![1, c, h / 3, w / 2],
            Self::Nearest2x => vec![1, c, h * 2, w * 2],
        };
        elements(&dims)?;
        Ok(Shape {
            kind: Kind::Float,
            dims,
        })
    }

    pub(crate) fn run(&self, x: &[f32], dims: &[usize], y: &mut [f32]) {
        match self {
            Self::Conv(f) => f.run(x, dims[2], dims[3], y),
            Self::Activate(f) => {
                for (v, &a) in y.iter_mut().zip(x) {
                    *v = f.apply(a);
                }
            }
            Self::MaxPool2 => {
                let (h, w) = (dims[2], dims[3]);
                for (src, dst) in x
                    .chunks_exact(h * w)
                    .zip(y.chunks_exact_mut((h / 2) * (w / 2)))
                {
                    for (pos, out) in dst.iter_mut().enumerate() {
                        let from = 2 * ((pos / (w / 2)) * w + pos % (w / 2));
                        *out = src[from]
                            .max(src[from + 1])
                            .max(src[from + w])
                            .max(src[from + w + 1]);
                    }
                }
            }
            Self::Mean3x2 => {
                let (h, w) = (dims[2], dims[3]);
                for (input, output) in x
                    .chunks_exact(h * w)
                    .zip(y.chunks_exact_mut((h / 3) * (w / 2)))
                {
                    for (pos, v) in output.iter_mut().enumerate() {
                        let p = (pos / (w / 2)) * 3 * w + 2 * (pos % (w / 2));
                        *v = (0..3)
                            .map(|r| input[p + r * w] + input[p + r * w + 1])
                            .sum::<f32>()
                            / 6.;
                    }
                }
            }
            Self::GlobalMean => {
                let n = dims[2] * dims[3];
                for (src, dst) in x.chunks_exact(n).zip(y) {
                    *dst = src.iter().sum::<f32>() / n as f32;
                }
            }
            Self::MaxPoolSame(size) => {
                let before = (size - 1) / 2;
                let after = size / 2;
                let (h, w) = (dims[2], dims[3]);
                for (src, dst) in x.chunks_exact(h * w).zip(y.chunks_exact_mut(h * w)) {
                    for (i, out) in dst.iter_mut().enumerate() {
                        let (r, c) = (i / w, i % w);
                        let rows = r.saturating_sub(before)..(r + after + 1).min(h);
                        let cols = c.saturating_sub(before)..(c + after + 1).min(w);
                        *out = rows
                            .flat_map(|row| &src[row * w + cols.start..row * w + cols.end])
                            .copied()
                            .fold(f32::NEG_INFINITY, f32::max);
                    }
                }
            }
            Self::Nearest2x => {
                for (row, src) in y.chunks_exact_mut(4 * dims[3]).zip(x.chunks_exact(dims[3])) {
                    for dst in row.chunks_exact_mut(2 * dims[3]) {
                        for (pair, &v) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src) {
                            *pair = [v, v];
                        }
                    }
                }
            }
        }
    }
}

impl Filter {
    fn run(&self, x: &[f32], h: usize, w: usize, y: &mut [f32]) {
        let [sy, sx] = self.stride;
        let (oh, ow) = (h.div_ceil(sy), w.div_ceil(sx));
        let cols = oh * ow;
        let [kh, kw] = self.size;
        let rows = self.channels * kh * kw;
        for (dst, &bias) in y.chunks_exact_mut(cols).zip(&self.bias) {
            dst.fill(bias);
        }
        let mut patches = vec![];
        let input = if [kh, kw, sy, sx] == [1; 4] {
            x
        } else {
            if !self.depthwise {
                patches.resize(rows * cols, 0.);
            }
            for index in 0..rows {
                let ch = index / (kh * kw);
                let dy = index / kw % kh;
                let dx = index % kw;
                let min_x = (kw / 2).saturating_sub(dx).div_ceil(sx);
                let max_x = (w + kw / 2).saturating_sub(dx).div_ceil(sx).min(ow);
                if max_x <= min_x {
                    continue;
                }
                let col = min_x * sx + dx - kw / 2;
                for r in 0..oh {
                    let iy = (r * sy + dy).wrapping_sub(kh / 2);
                    if iy >= h {
                        continue;
                    }
                    let src = &x[(ch * h + iy) * w + col..];
                    let a = r * ow + min_x;
                    let b = r * ow + max_x;
                    if self.depthwise {
                        let weight = self.weights[index];
                        let dst = &mut y[ch * cols + a..ch * cols + b];
                        for (d, &v) in dst.iter_mut().zip(src.iter().step_by(sx)) {
                            *d += v * weight;
                        }
                    } else {
                        let dst = &mut patches[index * cols + a..index * cols + b];
                        if sx == 1 {
                            dst.copy_from_slice(&src[..b - a]);
                        } else {
                            for (d, &v) in dst.iter_mut().zip(src.iter().step_by(sx)) {
                                *d = v;
                            }
                        }
                    }
                }
            }
            if self.depthwise {
                return;
            }
            &patches
        };
        // SAFETY: validated OIHW weights and planar input or im2col matrix.
        // All operands are contiguous row-major; output has a unique borrow.
        assert_eq!(self.weights.len(), self.outputs * rows);
        assert_eq!(input.len(), rows * cols);
        assert_eq!(y.len(), self.outputs * cols);
        unsafe {
            matrixmultiply::sgemm(
                self.outputs,
                rows,
                cols,
                1.,
                self.weights.as_ptr(),
                rows as isize,
                1,
                input.as_ptr(),
                cols as isize,
                1,
                1.,
                y.as_mut_ptr(),
                cols as isize,
                1,
            );
        }
    }
}

#[cfg(test)]
#[test]
fn same_upper_max_pool_looks_down_and_right_in_both_layouts() {
    let x = [3u8, 7, 5, 8, 2, 1];
    let mut actual = [0; 6];
    crate::kernels::max_pool(&x, &[1, 2, 3, 1], 2, &mut actual);
    assert_eq!(actual, [8, 7, 5, 8, 2, 1]);
    let mut y = [0.; 6];
    Reference::MaxPoolSame(2).run(&x.map(f32::from), &[1, 1, 2, 3], &mut y);
    assert_eq!(y, actual.map(f32::from));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pooling_ignores_padding_even_for_negative_channels() {
        let x = [-4., -5., -6., -2., -3., 1., 7., 2., 9., 3.];
        let mut out = [0.; 10];
        Reference::MaxPoolSame(5).run(&x, &[1, 2, 1, 5], &mut out);
        assert_eq!(out, [-4., -2., -2., -2., -2., 7., 9., 9., 9., 9.]);
    }
}
