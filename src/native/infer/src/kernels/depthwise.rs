//! Quantized NHWC depthwise convolution. Adjacent lanes are independent channels.
use crate::op::Depthwise;

#[inline(always)]
fn block<const N: usize>(c: &Depthwise, channel: usize, pixels: &[&[u8]; 9], out: &mut [u8]) {
    let mut sums = [0i32; N];
    sums.copy_from_slice(&c.bias[channel..channel + N]);
    for (&src, weights) in pixels.iter().zip(c.weights.chunks_exact(c.bias.len())) {
        // Missing pixels represent real zero and contribute nothing.
        if src.is_empty() {
            continue;
        }
        let values = &src[channel..channel + N];
        let weights = &weights[channel..channel + N];
        for k in 0..N {
            sums[k] += (values[k] as i32 - c.input_zero as i32) * (weights[k] as i8 as i32);
        }
    }
    let scale = &c.scale[channel..channel + N];
    for j in 0..N {
        out[j] = ((sums[j] as f32 * scale[j]).round_ties_even() + c.zero as f32) as u8;
    }
}

#[inline(always)]
fn rows(c: &Depthwise, src: &[u8], dims: &[usize], start: usize, dst: &mut [u8]) {
    let (h, w, channels) = (dims[1], dims[2], dims[3]);
    let output_width = w.div_ceil(c.stride);
    for (i, out) in dst.chunks_exact_mut(channels).enumerate() {
        let y = ((i + start) / output_width) * c.stride;
        let x = ((i + start) % output_width) * c.stride;
        let pixels = std::array::from_fn(|k| {
            let r = (y + k / 3).wrapping_sub(1);
            let col = (x + k % 3).wrapping_sub(1);
            if r >= h || col >= w {
                return &src[..0];
            }
            let index = (r * w + col) * channels;
            &src[index..index + channels]
        });
        let (blocks, tail) = out.as_chunks_mut::<16>();
        for (j, row) in blocks.iter_mut().enumerate() {
            block::<16>(c, j * 16, &pixels, row);
        }
        for (j, row) in tail.chunks_mut(1).enumerate() {
            block::<1>(c, j + blocks.len() * 16, &pixels, row);
        }
    }
}

pub(crate) fn depthwise(c: &Depthwise, src: &[u8], dims: &[usize], start: usize, dst: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: runtime dispatch verified AVX2. All memory accesses are checked.
        return unsafe { avx2(c, src, dims, start, dst) };
    }
    rows(c, src, dims, start, dst)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn avx2(c: &Depthwise, src: &[u8], dims: &[usize], start: usize, dst: &mut [u8]) {
    rows(c, src, dims, start, dst)
}

#[test]
fn image_edges_and_channel_tails_use_real_zero() {
    for stride in [1, 2] {
        let c = Depthwise {
            stride,
            input_zero: 128,
            zero: 100,
            weights: vec![255; 9 * 19],
            bias: vec![4; 19],
            scale: vec![0.5; 19],
        };
        let mut x = vec![130; 3 * 5 * 19];
        x[2 * 19 + 18] = 138;
        let mut y = vec![0; 3usize.div_ceil(stride) * 5usize.div_ceil(stride) * 19];
        for (i, part) in y.chunks_mut(2 * 19).enumerate() {
            depthwise(&c, &x, &[1, 3, 5, 19], 2 * i, part);
        }
        assert_eq!(y[0], 98);
        let mid = 2 / stride * 19;
        assert_eq!(y[mid], 96);
        assert_eq!(y[mid + 18], 92);
        assert_eq!(*y.last().unwrap(), 98);
    }
}
