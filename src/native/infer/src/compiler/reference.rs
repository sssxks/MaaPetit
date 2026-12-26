//! Compiler-only reference operations for range collection. These operations
//! cannot be serialized into a deployed model or run in the inference-only build.
use super::node::Attributes;
use super::params::{Params, dimensions};
use crate::shape::{Kind, Shape, elements};
use anyhow::{Context, Result, bail, ensure};

pub(crate) struct Filter {
    pub outputs: usize,
    pub channels: usize,
    pub size: usize,
    pub stride: usize,
    pub depthwise: bool,
    pub weights: Vec<f32>,
    pub bias: Vec<f32>,
}

impl Params<'_> {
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
            size: 1,
            stride: 1,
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
        let pad = (k / 2) as i64;
        let stride = node.list("strides").unwrap_or(&[1, 1]);
        ensure!(
            (1..=4096).contains(&outputs)
                && (1..=4096).contains(&channels)
                && matches!(k, 1 | 3)
                && w == k
                && (groups == 1 || (groups == outputs && c == 1 && k == 3))
                && node.string("auto_pad", b"NOTSET") == b"NOTSET"
                && node.list("pads").unwrap_or(&[0; 4]) == [pad; 4]
                && node.list("dilations").is_none_or(|d| d == [1, 1])
                && node.list("kernel_shape").is_none_or(|d| d == [k as i64; 2])
                && matches!(stride, [1, 1] | [2, 2]),
            "unsupported convolution geometry"
        );
        let bias = if node.input.len() == 3 {
            self.floats(2)?.into_owned()
        } else {
            vec![0.; outputs]
        };
        ensure!(bias.len() == outputs, "expected per-channel bias");
        Ok(Filter {
            outputs,
            channels,
            size: k,
            stride: stride[0] as usize,
            depthwise: groups != 1,
            weights: self.floats(1)?.into_owned(),
            bias,
        })
    }
}

pub(crate) enum Activation {
    Clip(f32),
    Silu,
}

impl Activation {
    pub(super) fn apply(&self, a: f32) -> f32 {
        match self {
            Self::Silu => a * (1. / (1. + (-a).exp())),
            Self::Clip(max) => a.clamp(0., *max),
        }
    }
}

pub(crate) enum Reference {
    Conv(Filter),
    Activate(Activation),
    MaxPool5,
    MaxPool2,
    GlobalMean,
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
                let (oh, ow) = (h.div_ceil(f.stride), w.div_ceil(f.stride));
                if !f.depthwise {
                    elements(&[c, f.size, f.size, oh, ow])?;
                }
                vec![1, f.outputs, oh, ow]
            }
            Self::Activate(_) | Self::MaxPool5 => input.dims.clone(),
            Self::MaxPool2 => vec![1, c, h / 2, w / 2],
            Self::GlobalMean => vec![1, c, 1, 1],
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
            Self::GlobalMean => {
                let n = dims[2] * dims[3];
                for (src, dst) in x.chunks_exact(n).zip(y) {
                    *dst = src.iter().sum::<f32>() / n as f32;
                }
            }
            Self::MaxPool5 => {
                let (h, w) = (dims[2], dims[3]);
                for (src, dst) in x.chunks_exact(h * w).zip(y.chunks_exact_mut(h * w)) {
                    for (i, out) in dst.iter_mut().enumerate() {
                        let (r, c) = (i / w, i % w);
                        let rows = r.saturating_sub(2)..(r + 3).min(h);
                        let cols = c.saturating_sub(2)..(c + 3).min(w);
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
        let (oh, ow) = (h.div_ceil(self.stride), w.div_ceil(self.stride));
        let cols = oh * ow;
        let k = self.size;
        let rows = self.channels * k * k;
        for (dst, &bias) in y.chunks_exact_mut(cols).zip(&self.bias) {
            dst.fill(bias);
        }
        let mut patches = vec![];
        let input = if k == 1 && self.stride == 1 {
            x
        } else {
            if !self.depthwise {
                patches.resize(rows * cols, 0.);
            }
            for index in 0..rows {
                let ch = index / (k * k);
                let dy = index / k % k;
                let dx = index % k;
                let min_x = (k / 2).saturating_sub(dx).div_ceil(self.stride);
                let max_x = (w + k / 2).saturating_sub(dx).div_ceil(self.stride).min(ow);
                if max_x <= min_x {
                    continue;
                }
                let col = min_x * self.stride + dx - k / 2;
                for r in 0..oh {
                    let iy = (r * self.stride + dy).wrapping_sub(k / 2);
                    if iy >= h {
                        continue;
                    }
                    let src = &x[(ch * h + iy) * w + col..];
                    let a = r * ow + min_x;
                    let b = r * ow + max_x;
                    if self.depthwise {
                        let weight = self.weights[index];
                        let dst = &mut y[ch * cols + a..ch * cols + b];
                        for (d, &v) in dst.iter_mut().zip(src.iter().step_by(self.stride)) {
                            *d += v * weight;
                        }
                    } else {
                        let dst = &mut patches[index * cols + a..index * cols + b];
                        if self.stride == 1 {
                            dst.copy_from_slice(&src[..b - a]);
                        } else {
                            for (d, &v) in dst.iter_mut().zip(src.iter().step_by(self.stride)) {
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
mod tests {
    use super::*;

    #[test]
    fn pooling_ignores_padding_even_for_negative_channels() {
        let x = [-4., -5., -6., -2., -3., 1., 7., 2., 9., 3.];
        let mut out = [0.; 10];
        Reference::MaxPool5.run(&x, &[1, 2, 1, 5], &mut out);
        assert_eq!(out, [-4., -2., -2., -2., -2., 7., 9., 9., 9., 9.]);
    }
}
