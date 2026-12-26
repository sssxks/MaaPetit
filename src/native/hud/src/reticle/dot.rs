//! Exact byte dot products for the zero-mean template scores.
use super::{Template, W};
use std::arch::aarch64::*;

/// One partial block overlaps the previous block. Mask only those repeated
/// pixels, so all loads stay within the real row, including a right-edge hit.
#[target_feature(enable = "dotprod")]
pub(super) fn moments(template: &Template, hp: &[u8], start: usize) -> (u32, u32, u32) {
    let width = template.width;
    assert!((16..=48).contains(&width));
    let rows = template.weights.chunks_exact(width);
    let data = &hp[start..];
    assert!(rows.len() <= data.chunks(W).len());
    assert!(data.len() >= (rows.len() - 1) * W + width);
    let tail = (width - 1) % 16 + 1;
    let mask: [u8; 16] = std::array::from_fn(|i| if i + tail >= 16 { 255 } else { 0 });
    // SAFETY: every row has at least width bytes in both buffers. The last
    // 16-byte load ends exactly at width. All three sums fit u32 even for
    // a solid 35×42 patch at maximum intensity.
    unsafe {
        let last = vld1q_u8(mask.as_ptr());
        let ones = vdupq_n_u8(1);
        let zero = vdupq_n_u32(0);
        let (mut sum, mut squares, mut dot) = (zero, zero, zero);
        for (row, weights) in data.chunks(W).zip(rows) {
            let mut block = |offset, mask| {
                let p = vandq_u8(vld1q_u8(row.as_ptr().add(offset)), mask);
                let w = vld1q_u8(weights.as_ptr().add(offset));
                sum = vdotq_u32(sum, p, ones);
                squares = vdotq_u32(squares, p, p);
                dot = vdotq_u32(dot, p, w);
            };
            if width > 16 {
                block(0, vdupq_n_u8(255));
            }
            if width > 32 {
                block(16, vdupq_n_u8(255));
            }
            block(width - 16, last);
        }
        (vaddvq_u32(sum), vaddvq_u32(squares), vaddvq_u32(dot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_dot_blocks_match_the_scalar_sum_at_the_end_of_a_frame() {
        if !std::arch::is_aarch64_feature_detected!("dotprod") {
            return;
        }
        let pixels: Vec<u8> = (0..W * 42).map(|i| (i * 107 + i / 29) as u8).collect();
        let tile = std::array::from_fn(|i| (i * 31 % 16) as u8);
        for scale in super::super::SCALES {
            let t = Template::new(&tile, scale);
            let start = pixels.len() - W * (t.height - 1) - t.width;
            for offset in 0..16 {
                // SAFETY: the running CPU supports dot products.
                let arm = unsafe { moments(&t, &pixels, start - offset) };
                assert_eq!(
                    arm,
                    t.moments(&pixels, start - offset),
                    "scale {scale}, offset {offset}"
                );
            }
        }
    }
}
