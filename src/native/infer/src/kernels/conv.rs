use crate::op::Conv;

/// Read a spatial window from NHWC as a flat dot product. Zero padding
/// represents real zero, which may have a nonzero activation byte.
fn window(c: &Conv, x: &[u8], dims: &[usize], pixel: usize, output: &mut [u8]) {
    let (h, w) = (dims[1], dims[2]);
    let out_width = w.div_ceil(c.stride);
    let y = pixel / out_width * c.stride;
    let col = pixel % out_width * c.stride;
    let k = c.kernel;
    // Interior windows span three contiguous channel runs per row.
    // Keep the RGB stem constant-sized so LLVM inlines its nine-byte copies.
    if k == 3 && y >= 1 && col >= 1 && y + 1 < h && col + 1 < w {
        let channels = c.channels;
        let row = w * channels;
        let src = &x[((y - 1) * w + col - 1) * channels..];
        if channels == 3 {
            output[..9].copy_from_slice(&src[..9]);
            output[9..18].copy_from_slice(&src[row..row + 9]);
            output[18..27].copy_from_slice(&src[2 * row..2 * row + 9]);
            output[27] = 0;
        } else {
            let n = channels * 3;
            output[..n].copy_from_slice(&src[..n]);
            output[n..2 * n].copy_from_slice(&src[row..row + n]);
            output[2 * n..3 * n].copy_from_slice(&src[2 * row..2 * row + n]);
            output[3 * n..].fill(0);
        }
        return;
    }
    for v in 0..k {
        let row = (y + v).wrapping_sub(k / 2);
        for u in 0..k {
            let px = (col + u).wrapping_sub(k / 2);
            let start = (v * k + u) * c.channels;
            let slice = &mut output[start..start + c.channels];
            if row < h && px < w {
                let src = (row * w + px) * c.channels;
                slice.copy_from_slice(&x[src..src + c.channels]);
            } else {
                slice.fill(c.pad_value);
            }
        }
    }
    output[k * k * c.channels..].fill(0);
}

fn scalar(
    center: i32,
    c: &Conv,
    x: &[u8],
    dims: &[usize],
    start: usize,
    dst: &mut [u8],
    scratch: &mut [u8],
) {
    let depth = c.depth();
    let input = &mut scratch[..depth];
    for (i, row) in dst.chunks_exact_mut(c.outputs).enumerate() {
        window(c, x, dims, start + i, input);
        for (block, out) in row.chunks_mut(16).enumerate() {
            let mut sums = [0i32; 16];
            let offset = block * 16;
            sums.copy_from_slice(&c.bias[offset..offset + 16]);
            let weights = &c.weights[offset * depth..(offset + 16) * depth];
            for (a, b) in input
                .as_chunks::<4>()
                .0
                .iter()
                .zip(weights.as_chunks::<64>().0)
            {
                for (sum, w) in sums.iter_mut().zip(b.as_chunks::<4>().0) {
                    for j in 0..4 {
                        *sum += (i32::from(a[j]) - center) * i32::from(w[j] as i8);
                    }
                }
            }
            for (j, v) in out.iter_mut().enumerate() {
                let scaled = sums[j] as f32 * c.scale[offset + j];
                let q = (scaled.round_ties_even() + c.zero as f32) as u8;
                *v = if c.activation.is_empty() {
                    q
                } else {
                    c.activation[q as usize]
                };
            }
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod arm;
#[cfg(target_arch = "x86_64")]
mod x86;

// A complete pixel tile is requantized to bytes. Token tiles keep their
// real-valued output and can end with fewer live rows than the kernel tile.
enum Tile<'a> {
    Pixels(&'a mut [u8]),
    Tokens(&'a [f32], &'a mut [f32]),
}

type TileKernel = unsafe fn(&Conv, &[u8], Tile<'_>);

/// A kernel is selected once at session creation, before entering the hot path.
#[derive(Clone, Copy)]
pub struct Cpu {
    pub(crate) name: &'static str,
    tile: usize,
    center: i32,
    run: Option<TileKernel>,
}

impl Cpu {
    pub fn name(self) -> &'static str {
        self.name
    }

    pub fn portable() -> Self {
        Self {
            name: "portable",
            tile: 1,
            center: 0,
            run: None,
        }
    }

    /// Supported convolution kernels in preference order. The profiler can
    /// exercise slower fallbacks on a newer CPU without bypassing ISA checks.
    pub fn available() -> impl Iterator<Item = Self> {
        [
            #[cfg(target_arch = "x86_64")]
            (is_x86_feature_detected!("avx512vnni")
                && is_x86_feature_detected!("avx512bw")
                && is_x86_feature_detected!("avx512vl"))
            .then_some(Self {
                name: "avx512vnni",
                tile: 8,
                center: 0,
                run: Some(x86::vnni),
            }),
            #[cfg(target_arch = "x86_64")]
            (is_x86_feature_detected!("avx2") && is_x86_feature_detected!("avxvnni")).then_some(
                Self {
                    name: "avxvnni",
                    tile: 8,
                    center: 0,
                    run: Some(x86::avx_vnni),
                },
            ),
            #[cfg(target_arch = "x86_64")]
            is_x86_feature_detected!("avx2").then_some(Self {
                name: "avx2",
                tile: 8,
                center: 0,
                run: Some(x86::avx2),
            }),
            #[cfg(target_arch = "aarch64")]
            std::arch::is_aarch64_feature_detected!("dotprod").then_some(Self {
                name: "sdot",
                tile: 4,
                center: 128,
                run: Some(arm::dot),
            }),
            Some(Self::portable()),
        ]
        .into_iter()
        .flatten()
    }

    pub fn detect() -> Self {
        Self::available().next().unwrap()
    }

    pub(crate) fn prepare(self, conv: &mut Conv) {
        #[cfg(target_arch = "aarch64")]
        if self.center == 128 {
            arm::center_bias(conv);
        }
        #[cfg(not(target_arch = "aarch64"))]
        let _ = conv;
    }

    pub(crate) fn scratch(self, c: &Conv) -> usize {
        (c.depth() + c.outputs) * self.tile
    }

    pub(crate) fn tile(self) -> usize {
        self.tile
    }

    /// Quantize each token independently. Restore the per-token and per-output
    /// scales only after the integer product, keeping the CTC logits in FP32.
    pub(crate) fn project(self, c: &Conv, x: &[f32], out: &mut [f32], scratch: &mut [u8]) {
        let depth = c.depth();
        let mut scales = [0.; 8];
        let patch = &mut scratch[..self.tile * depth];
        for (rows, dst) in x
            .chunks(self.tile * c.channels)
            .zip(out.chunks_mut(self.tile * c.outputs))
        {
            let count = rows.len() / c.channels;
            for (i, row) in rows.chunks_exact(c.channels).enumerate() {
                let scale = (row.iter().fold(0.0f32, |m, v| m.max(v.abs())) / 127.).max(1e-12);
                scales[i] = scale;
                let input = &mut patch[i * depth..(i + 1) * depth];
                for (&v, d) in row.iter().zip(&mut *input) {
                    *d = ((v / scale).round_ties_even() + 128.) as u8;
                }
                input[c.channels..].fill(128);
            }
            if let Some(kernel) = self.run {
                assert_eq!(dst.len(), count * c.outputs);
                // SAFETY: CPU dispatch checked the ISA, the packed matrix is
                // validated, and scratch holds a full initialized input tile.
                // Only the first count rows are stored by the token epilogue.
                unsafe {
                    kernel(c, patch, Tile::Tokens(&scales[..count], dst));
                }
            } else {
                self.dense_tile(c, patch, &scales[..count], dst);
            }
        }
    }

    fn dense_tile(self, c: &Conv, patch: &[u8], scales: &[f32], out: &mut [f32]) {
        let depth = c.depth();
        for ((input, &scale), dst) in patch
            .chunks_exact(depth)
            .zip(scales)
            .zip(out.chunks_exact_mut(c.outputs))
        {
            for (block, row) in dst.chunks_mut(16).enumerate() {
                let o = block * 16;
                let mut sums = [0i32; 16];
                sums.copy_from_slice(&c.bias[o..o + 16]);
                let weights = &c.weights[o * depth..(o + 16) * depth];
                for (a, w) in input
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(weights.as_chunks::<64>().0)
                {
                    for (v, b) in sums.iter_mut().zip(w.as_chunks::<4>().0) {
                        for k in 0..4 {
                            *v += (i32::from(a[k]) - self.center) * i32::from(b[k] as i8);
                        }
                    }
                }
                for (j, v) in row.iter_mut().enumerate() {
                    *v = sums[j] as f32 * c.scale[o + j] * scale;
                }
            }
        }
    }

    pub(crate) fn convolve(
        self,
        c: &Conv,
        x: &[u8],
        dims: &[usize],
        origin: usize,
        dst: &mut [u8],
        scratch: &mut [u8],
    ) {
        let mut start = origin;
        if let Some(kernel) = self.run {
            let depth = c.depth();
            let tile = self.tile;
            let step = tile * c.outputs;
            let complete = dst.len() / step * step;
            let block_size = (16384 / step).max(1) * step;
            for group in dst[..complete].chunks_mut(block_size) {
                for out in group.chunks_exact_mut(step) {
                    let direct = c.kernel == 1 && c.stride == 1 && c.channels == depth;
                    let patch = if direct {
                        &x[start * depth..(start + tile) * depth]
                    } else {
                        let block = &mut scratch[..depth * tile];
                        for (index, row) in block.chunks_exact_mut(depth).enumerate() {
                            window(c, x, dims, start + index, row);
                        }
                        block
                    };
                    // SAFETY: detect checks ISA support. Validated model geometry
                    // guarantees exactly tile * depth input bytes and tile * O output bytes.
                    unsafe {
                        kernel(c, patch, Tile::Pixels(out));
                    }
                    start += tile;
                }
                if !c.activation.is_empty() {
                    super::lookup::activate(group, &c.activation);
                }
            }
            let tail = &mut dst[complete..];
            if !tail.is_empty() {
                // Short spatial rows can still have thousands of channels.
                // Inactive lanes touch only initialized, private scratch.
                let (patch, rest) = scratch.split_at_mut(depth * tile);
                let tmp = &mut rest[..step];
                for (i, row) in patch
                    .chunks_exact_mut(depth)
                    .take(tail.len() / c.outputs)
                    .enumerate()
                {
                    window(c, x, dims, start + i, row);
                }
                // SAFETY: same full input and output tile as above.
                unsafe { kernel(c, patch, Tile::Pixels(tmp)) };
                tail.copy_from_slice(&tmp[..tail.len()]);
                if !c.activation.is_empty() {
                    super::lookup::activate(tail, &c.activation);
                }
            }
        } else {
            scalar(self.center, c, x, dims, start, dst, scratch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_scales_and_dense_channel_tails_agree_across_kernels() {
        for outputs in [3usize, 11, 16, 23, 120, 18710] {
            let channels = 17usize;
            let n = outputs.next_multiple_of(16);
            let x: Vec<_> = (0..13 * channels)
                .map(|i| {
                    if i < channels {
                        0.
                    } else {
                        ((i * 97) as i8 as f32) * (i / channels) as f32 / 51.
                    }
                })
                .collect();
            let run = |cpu: Cpu| {
                let mut c = Conv {
                    kernel: 1,
                    stride: 1,
                    channels,
                    outputs,
                    zero: 0,
                    pad_value: 128,
                    weights: (0..20 * n).map(|k| (k * 137) as u8).collect(),
                    bias: vec![17; n],
                    scale: (0..n).map(|i| 0.007 + 0.001 * (i % 17) as f32).collect(),
                    activation: vec![],
                };
                c.validate_dense().unwrap();
                cpu.prepare(&mut c);
                let mut out = vec![0.; 13 * outputs];
                cpu.project(&c, &x, &mut out, &mut vec![0; 20 * cpu.tile()]);
                out
            };
            let reference = run(Cpu::portable());
            for cpu in Cpu::available() {
                assert_eq!(reference, run(cpu), "{} outputs={outputs}", cpu.name());
            }
        }
    }

    #[test]
    fn dispatched_dot_products_match_scalar_on_borders_and_channel_tails() {
        for (channels, outputs, kernel, stride) in [(3, 17, 3, 2), (16, 2, 1, 1), (5, 16, 3, 1)] {
            let mut c = Conv {
                channels,
                outputs,
                kernel,
                stride,
                pad_value: 75,
                zero: 123,
                weights: vec![],
                bias: vec![17; outputs.next_multiple_of(16)],
                scale: vec![1. / 233.; outputs.next_multiple_of(16)],
                activation: (0..=255).rev().collect(),
            };
            c.weights = (0..c.depth() * outputs.next_multiple_of(16))
                .map(|k| (k * 91) as u8)
                .collect();
            c.validate().unwrap();
            let x: Vec<_> = (0..7 * 11 * channels).map(|i| (i * 137) as u8).collect();
            let mut run = |cpu: Cpu| {
                cpu.prepare(&mut c);
                let mut out = vec![0; 7usize.div_ceil(stride) * 11usize.div_ceil(stride) * outputs];
                cpu.convolve(
                    &c,
                    &x,
                    &[1, 7, 11, channels],
                    0,
                    &mut out,
                    &mut vec![0; cpu.scratch(&c)],
                );
                out
            };
            let reference = run(Cpu::portable());
            for kernel in Cpu::available().filter(|cpu| cpu.run.is_some()) {
                assert_eq!(reference, run(kernel), "{}", kernel.name());
            }
        }
    }
}
