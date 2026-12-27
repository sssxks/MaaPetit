//! Two adjacent outputs share a transposed window. Each SDOT lane
//! accumulates one channel, with three filter columns and a zero pad.
use super::{Depthwise, neon, rows};
use core::arch::aarch64::*;

#[inline]
#[target_feature(enable = "neon")]
fn columns(a: uint8x16_t, b: uint8x16_t, c: uint8x16_t, d: uint8x16_t) -> [int8x16_t; 4] {
    let lo = vreinterpretq_u16_u8(vzip1q_u8(a, b));
    let hi = vreinterpretq_u16_u8(vzip2q_u8(a, b));
    let left = vreinterpretq_u16_u8(vzip1q_u8(c, d));
    let right = vreinterpretq_u16_u8(vzip2q_u8(c, d));
    [
        vreinterpretq_s8_u16(vzip1q_u16(lo, left)),
        vreinterpretq_s8_u16(vzip2q_u16(lo, left)),
        vreinterpretq_s8_u16(vzip1q_u16(hi, right)),
        vreinterpretq_s8_u16(vzip2q_u16(hi, right)),
    ]
}

/// # Safety
/// Caller verifies DotProd, nine taps, matching bias and scale arrays,
/// complete 16-channel blocks, and strides of one or two.
#[target_feature(enable = "dotprod")]
pub(super) unsafe fn dot<const SX: usize>(
    c: &Depthwise,
    src: &[u8],
    dims: &[usize],
    mut start: usize,
    mut dst: &mut [u8],
) {
    let (height, width, channels) = (dims[1], dims[2], dims[3]);
    let output_width = width.div_ceil(SX);
    let pitch = width.checked_mul(channels).expect("validated row");
    let sign = vdupq_n_u8(128);
    let zero = vdupq_n_s32(c.zero as i32);
    assert_eq!(Some(src.len()), height.checked_mul(pitch));
    assert!(dst.len().is_multiple_of(channels));

    while !dst.is_empty() {
        let x = start % output_width * SX;
        let y = start / output_width * c.stride;
        let left = dst.len() / channels;
        let interior = (width - x - 1).div_ceil(SX).min(left);
        if x == 0 || interior < 2 || y == 0 || y + 1 >= height {
            // Chunks from the worker pool can start or end inside a row.
            // Use the existing padded kernel for borders and unpaired tails.
            let count = if x == 0 && y > 0 && y + 1 < height {
                1
            } else {
                (output_width - start % output_width).min(left)
            };
            let (edge, tail) = dst.split_at_mut(count * channels);
            rows::<9>(c, SX, src, dims, start, edge, |c, p, b| {
                // SAFETY: DotProd implies NEON. rows supplies complete channel blocks.
                unsafe { neon(c, p, b) }
            });
            start += count;
            dst = tail;
            continue;
        }
        let count = interior / 2 * 2;
        let (out, tail) = dst.split_at_mut(channels * count);
        let base = ((y - 1) * width + x - 1) * channels;

        // SAFETY: all taps, biases and scales have 'channels' elements and
        // each iteration covers 16 of them. Both centers are interior, so the
        // four (SX=1) or five (SX=2) input columns lie inside all three rows.
        // Each store is within the pair reserved by split_at_mut above.
        unsafe {
            for j in (0..channels).step_by(16) {
                let weights: [_; 3] = std::array::from_fn(|r| {
                    let tap =
                        |k: usize| vld1q_u8(c.weights.as_ptr().add((r * 3 + k) * channels + j));
                    columns(tap(0), tap(1), tap(2), vdupq_n_u8(0))
                });
                // XOR centers bytes at 128 for signed products. Subtract
                // (input_zero - 128) * sum(weights) once per row segment.
                let b = vld1q_s32_x4(c.bias.as_ptr().add(j));
                let z = vdupq_n_s8(c.input_zero.wrapping_sub(128) as i8);
                let mut bias = [b.0, b.1, b.2, b.3];
                for (k, value) in bias.iter_mut().enumerate() {
                    let mut correction = vdupq_n_s32(0);
                    for row in weights {
                        correction = vdotq_s32(correction, z, row[k]);
                    }
                    *value = vsubq_s32(*value, correction);
                }
                for i in (0..count).step_by(2) {
                    let mut a = bias;
                    let mut b = bias;
                    for (row, taps) in weights.iter().enumerate() {
                        let input = src.as_ptr().add(base + row * pitch + j + i * SX * channels);
                        let pixel = |k: usize| veorq_u8(vld1q_u8(input.add(k * channels)), sign);
                        let (p2, p3) = (pixel(2), pixel(3));
                        let first = columns(pixel(0), pixel(1), p2, p3);
                        // At stride one [w0,w1,w2,0] and [0,w0,w1,w2]
                        // use exactly the same four columns.
                        let second = if SX == 1 {
                            first
                        } else {
                            columns(p2, p3, pixel(4), vdupq_n_u8(0))
                        };
                        for k in 0..4 {
                            let w = taps[k];
                            let right = if SX == 1 {
                                vreinterpretq_s8_u32(vshlq_n_u32::<8>(vreinterpretq_u32_s8(w)))
                            } else {
                                w
                            };
                            a[k] = vdotq_s32(a[k], first[k], w);
                            b[k] = vdotq_s32(b[k], second[k], right);
                        }
                    }
                    let scale = vld1q_f32_x4(c.scale.as_ptr().add(j));
                    let narrow = |v, scale| {
                        vqmovn_s32(vqaddq_s32(
                            zero,
                            vcvtnq_s32_f32(vmulq_f32(vcvtq_f32_s32(v), scale)),
                        ))
                    };
                    for (offset, sums) in [a, b].into_iter().enumerate() {
                        let lo = vqmovun_s16(vcombine_s16(
                            narrow(sums[0], scale.0),
                            narrow(sums[1], scale.1),
                        ));
                        let hi = vqmovun_s16(vcombine_s16(
                            narrow(sums[2], scale.2),
                            narrow(sums[3], scale.3),
                        ));
                        vst1q_u8(
                            out.as_mut_ptr().add((i + offset) * channels + j),
                            vcombine_u8(lo, hi),
                        );
                    }
                }
            }
        }
        start += count;
        dst = tail;
    }
}
