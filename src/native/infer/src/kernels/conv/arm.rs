use super::{Conv, Tile};
use core::arch::aarch64::*;

/// Convert unsigned inputs to signed by subtracting 128 in the dot product.
/// Fold the opposite correction into the bias once per session.
pub(super) fn center_bias(c: &mut Conv) {
    let depth = c.depth();
    for (block, weights) in c.weights.chunks_exact(depth * 16).enumerate() {
        for group in weights.as_chunks::<64>().0 {
            for (j, w) in group.as_chunks::<4>().0.iter().enumerate() {
                let sum: i32 = w.iter().map(|&v| i32::from(v as i8)).sum();
                c.bias[block * 16 + j] += 128 * sum;
            }
        }
    }
}

/// SAFETY: SDOT is available, the bias has been centered, and four complete
/// pixels of input and output are provided. Packed K and O have zero tails.
#[target_feature(enable = "dotprod")]
pub(super) unsafe fn dot(c: &Conv, patch: &[u8], mut out: Tile<'_>) {
    let depth = c.depth();
    let sign = vdupq_n_u8(128);
    let zero = vdupq_n_s32(c.zero as i32);
    // SAFETY: each 16-channel group occupies 16*depth bytes. All vector
    // reads are within that group or one pixel. Tail stores are shortened.
    unsafe {
        for o in (0..c.outputs).step_by(16) {
            let b = vld1q_s32_x4(c.bias.as_ptr().add(o));
            let mut sums = [[b.0, b.1, b.2, b.3]; 4];
            let mut w = c.weights.as_ptr().add(o * depth);
            let mut k = 0;
            while k + 16 <= depth {
                let load = |p: usize| {
                    vreinterpretq_s8_u8(veorq_u8(sign, vld1q_u8(patch.as_ptr().add(p * depth + k))))
                };
                let a = [load(0), load(1), load(2), load(3)];
                macro_rules! dot4 {
                    ($lane:literal) => {
                        for j in 0..4 {
                            let v = vld1q_s8(w.cast());
                            w = w.add(16);
                            for i in 0..4 {
                                sums[i][j] = vdotq_laneq_s32::<$lane>(sums[i][j], v, a[i]);
                            }
                        }
                    };
                }
                dot4!(0);
                dot4!(1);
                dot4!(2);
                dot4!(3);
                k += 16;
            }
            while k < depth {
                let load = |p: usize| {
                    let word = patch
                        .as_ptr()
                        .add(p * depth + k)
                        .cast::<u32>()
                        .read_unaligned();
                    vreinterpretq_s8_u8(veorq_u8(sign, vreinterpretq_u8_u32(vdupq_n_u32(word))))
                };
                let a = [load(0), load(1), load(2), load(3)];
                let group = vld1q_s8_x4(w.cast());
                w = w.add(64);
                for (j, v) in [group.0, group.1, group.2, group.3].into_iter().enumerate() {
                    for i in 0..4 {
                        sums[i][j] = vdotq_s32(sums[i][j], v, a[i]);
                    }
                }
                k += 4;
            }
            let out = match &mut out {
                Tile::Pixels(dst) => dst,
                Tile::Tokens(scales, dst) => {
                    for (i, (&factor, row)) in scales.iter().zip(sums).enumerate() {
                        for (j, sum) in row.into_iter().enumerate() {
                            let col = o + 4 * j;
                            if col >= c.outputs {
                                break;
                            }
                            let scale = vld1q_f32(c.scale.as_ptr().add(col));
                            let v = vmulq_n_f32(vmulq_f32(vcvtq_f32_s32(sum), scale), factor);
                            let at = i * c.outputs + col;
                            if col + 4 <= c.outputs {
                                vst1q_f32(dst.as_mut_ptr().add(at), v);
                            } else {
                                let mut tail = [0.; 4];
                                vst1q_f32(tail.as_mut_ptr(), v);
                                dst[at..at + c.outputs - col]
                                    .copy_from_slice(&tail[..c.outputs - col]);
                            }
                        }
                    }
                    continue;
                }
            };
            for (i, row) in sums.into_iter().enumerate() {
                let narrow = |j: usize| {
                    let scale = vld1q_f32(c.scale.as_ptr().add(o + 4 * j));
                    let scaled = vmulq_f32(vcvtq_f32_s32(row[j]), scale);
                    vqmovn_s32(vqaddq_s32(zero, vcvtnq_s32_f32(scaled)))
                };
                let y = vcombine_u8(
                    vqmovun_s16(vcombine_s16(narrow(0), narrow(1))),
                    vqmovun_s16(vcombine_s16(narrow(2), narrow(3))),
                );
                let at = i * c.outputs + o;
                if c.outputs - o >= 16 {
                    vst1q_u8(out.as_mut_ptr().add(at), y);
                } else {
                    let mut tail = [0; 16];
                    vst1q_u8(tail.as_mut_ptr(), y);
                    out[at..at + c.outputs - o].copy_from_slice(&tail[..c.outputs - o]);
                }
            }
        }
    }
}
