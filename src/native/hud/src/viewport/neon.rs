//! The touch viewport always expands four source pixels into five.
//! The two passes preserve the byte rounding of the scalar conversion.
use super::{LINE, ONE, taps};
use std::arch::aarch64::*;

type Row = [u16; LINE];
pub(super) const ZERO: Row = [0; LINE];

#[inline]
#[target_feature(enable = "neon")]
fn pair(a: uint8x8_t, b: uint8x8_t, weights: int16x8_t) -> uint16x8_t {
    // (a * (2048 - w) + b * w) >> 4 = 128*a + floor((b-a)*w/16).
    // The difference scaled by 128 fits i16. SQDMULH shifts by 15,
    // so scaling w by 16 gives the exact signed floor with no saturation.
    let a = vreinterpretq_s16_u16(vshll_n_u8::<7>(a));
    let b = vreinterpretq_s16_u16(vshll_n_u8::<7>(b));
    vreinterpretq_u16_s16(vaddq_s16(a, vqdmulhq_s16(vsubq_s16(b, a), weights)))
}

pub(super) fn horizontal(src: &[u8; LINE], dst: &mut Row) {
    // BGRA stays interleaved. Pairs 4 and 5 interpolate the same two
    // pixels with reversed weights at the boundary between the groups.
    // SAFETY: This module requires AArch64 NEON. Each
    // iteration reads pixels [127+8*i, 136+8*i], including one pixel
    // outside the crop at either end, within the full 1280-pixel row.
    unsafe {
        let weights = |a: usize, b: usize| {
            let right = |w| (taps(w, 1024).2 * 16) as i16;
            vcombine_s16(vdup_n_s16(right(a)), vdup_n_s16(right(b)))
        };
        let w0 = weights(0, 1);
        let w1 = weights(2, 3);
        let w2 = weights(4, 0);
        let w3 = weights(1, 2);
        let w4 = weights(3, 4);
        for (i, block) in dst.as_chunks_mut::<40>().0.iter_mut().enumerate() {
            let p = src.as_ptr().add(4 * (127 + 8 * i));
            let at = |j: usize| vld1_u8(p.add(4 * j));
            let middle = vreinterpret_u32_u8(at(4));
            let left = vreinterpret_u8_u32(vdup_lane_u32::<0>(middle));
            let right = vreinterpret_u8_u32(vdup_lane_u32::<1>(middle));
            let out = block.as_mut_ptr();
            vst1q_u16(out, pair(at(0), at(1), w0));
            vst1q_u16(out.add(8), pair(at(2), at(3), w1));
            vst1q_u16(out.add(16), pair(left, right, w2));
            vst1q_u16(out.add(24), pair(at(5), at(6), w3));
            vst1q_u16(out.add(32), pair(at(7), at(8), w4));
        }
    }
    for c in 0..4 {
        dst[c] = u16::from(src[128 * 4 + c]) << 7;
        dst[LINE - 4 + c] = u16::from(src[1151 * 4 + c]) << 7;
    }
}

#[inline]
#[target_feature(enable = "neon")]
fn high(x: uint16x8_t, w: uint16x8_t) -> uint16x8_t {
    // Horizontal output never exceeds 255 * 128, and weights are at most
    // 2048. Both are positive i16 values or zero. SQDMULH gives product
    // >> 15 without saturation. One more shift gives the unsigned high half.
    let h = vqdmulhq_s16(vreinterpretq_s16_u16(x), vreinterpretq_s16_u16(w));
    vshrq_n_u16::<1>(vreinterpretq_u16_s16(h))
}

pub(super) fn vertical(a: &Row, b: &Row, w: u32, dst: &mut [u8; LINE]) {
    // SAFETY: each 32-pixel block has eight independent 16-byte stores
    // and the same number of 16-element reads in each input row. Both
    // inputs are read-only and disjoint from the destination.
    unsafe {
        let top = vdupq_n_u16((ONE - w) as u16);
        let bottom = vdupq_n_u16(w as u16);
        let alpha = vreinterpretq_u8_u32(vdupq_n_u32(u32::from_ne_bytes([0, 0, 0, 255])));
        for (j, out) in dst.as_chunks_mut::<128>().0.iter_mut().enumerate() {
            let mix = |offset: usize| {
                let x = vld1q_u16(a.as_ptr().add(offset));
                let y = vld1q_u16(b.as_ptr().add(offset));
                vrshrn_n_u16::<2>(vaddq_u16(high(x, top), high(y, bottom)))
            };
            for i in 0..8 {
                let base = j * 128 + 16 * i;
                let bgra = vcombine_u8(mix(base), mix(base + 8));
                vst1q_u8(out.as_mut_ptr().add(16 * i), vorrq_u8(bgra, alpha));
            }
        }
    }
}
