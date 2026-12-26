use crate::op::Conv;

/// Read a spatial window from NHWC as a flat dot product. Zero padding
/// represents real zero, which may have a nonzero activation byte.
fn window(c: &Conv, x: &[u8], dims: &[usize], pixel: usize, output: &mut [u8]) {
    let (h, w) = (dims[1], dims[2]);
    let out_width = w.div_ceil(c.stride);
    let y = pixel / out_width * c.stride;
    let col = pixel % out_width * c.stride;
    let k = c.kernel;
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

pub(crate) fn convolve(c: &Conv, x: &[u8], dims: &[usize], dst: &mut [u8], scratch: &mut [u8]) {
    let depth = c.depth();
    let input = &mut scratch[..depth];
    for (i, row) in dst.chunks_exact_mut(c.outputs).enumerate() {
        window(c, x, dims, i, input);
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
                        *sum += i32::from(a[j]) * i32::from(w[j] as i8);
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
