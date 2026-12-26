//! AVX2 kernels for the desktop detector.
use super::{Detector, H, HALF, W, clear_hud};
use std::arch::x86_64::*;

#[target_feature(enable = "avx2")]
pub(super) fn extract(d: &mut Detector, pixels: &[[u8; 4]]) {
    assert_eq!(pixels.len(), W * H);
    assert_eq!(d.ring.len(), W * H);
    assert_eq!(d.scratch.len(), W * H);
    assert_eq!(d.red.len(), W * H);
    assert_eq!(d.small.len(), HALF * (H / 2));
    const { assert!(W.is_multiple_of(8) && H.is_multiple_of(2)) }
    for (y, row) in pixels.as_chunks::<W>().0.iter().enumerate() {
        for (k, chunk) in row.as_chunks::<8>().0.iter().enumerate() {
            let i = y * W + k * 8;
            // SAFETY: eight packed BGRA pixels occupy exactly 32 bytes.
            let p = unsafe { _mm256_loadu_si256(chunk.as_ptr().cast()) };
            let byte = _mm256_set1_epi32(255);
            let b = _mm256_and_si256(p, byte);
            let g = _mm256_and_si256(_mm256_srli_epi32::<8>(p), byte);
            let r = _mm256_and_si256(_mm256_srli_epi32::<16>(p), byte);
            let v = _mm256_max_epi32(r, _mm256_max_epi32(g, b));
            let delta = _mm256_sub_epi32(v, _mm256_min_epi32(r, _mm256_min_epi32(g, b)));
            // Exact integer inputs. Nonintegral quotients are at least
            // 1/255 from an integer, far beyond one f32 ulp here.
            let num = _mm256_add_epi32(_mm256_mullo_epi32(delta, byte), _mm256_srli_epi32::<1>(v));
            let value = _mm256_cvtepi32_ps(v);
            let sat = _mm256_cvttps_epi32(_mm256_div_ps(
                _mm256_cvtepi32_ps(num),
                _mm256_max_ps(value, _mm256_set1_ps(1.0)),
            ));
            let hue = _mm256_mullo_epi32(
                _mm256_abs_epi32(_mm256_sub_epi32(g, b)),
                _mm256_set1_epi32(60),
            );
            let limit = _mm256_mullo_epi32(delta, _mm256_set1_epi32(17));
            let red = _mm256_andnot_si256(
                _mm256_cmpgt_epi32(hue, limit),
                _mm256_and_si256(
                    _mm256_cmpeq_epi32(v, r),
                    _mm256_and_si256(
                        _mm256_cmpgt_epi32(v, _mm256_set1_epi32(149)),
                        _mm256_cmpgt_epi32(sat, _mm256_set1_epi32(119)),
                    ),
                ),
            );
            let flags = _mm_packs_epi32(
                _mm256_castsi256_si128(red),
                _mm256_extracti128_si256::<1>(red),
            );
            let flags = _mm_abs_epi8(_mm_packs_epi16(flags, flags));
            let s = _mm256_cvtepi32_ps(sat);
            let response = |factor| {
                _mm256_max_ps(
                    _mm256_setzero_ps(),
                    _mm256_sub_ps(value, _mm256_mul_ps(s, _mm256_set1_ps(factor))),
                )
            };
            let ring = response(0.35);
            let white = response(0.45);
            // Round positive ties up without rounding a near-tie to a tie.
            let scaled = _mm256_mul_ps(white, _mm256_set1_ps(100.0));
            let floor = _mm256_floor_ps(scaled);
            let up = _mm256_cmp_ps::<_CMP_GE_OQ>(_mm256_sub_ps(scaled, floor), _mm256_set1_ps(0.5));
            let rounded = _mm256_sub_epi32(_mm256_cvttps_epi32(floor), _mm256_castps_si256(up));
            let q = _mm256_mul_ps(white, _mm256_set1_ps(0.25));
            let lo = _mm256_castps256_ps128(q);
            let hi = _mm256_extractf128_ps::<1>(q);
            let even = _mm_shuffle_ps::<0x88>(lo, hi);
            let odd = _mm_shuffle_ps::<0xdd>(lo, hi);
            // SAFETY: the checked planes cover eight full and four half
            // pixels per chunk. Packed comparison bytes are exactly 0 or 1.
            unsafe {
                _mm_storel_epi64(d.red.as_mut_ptr().add(i).cast(), flags);
                _mm256_storeu_ps(d.ring.as_mut_ptr().add(i), ring);
                _mm256_storeu_si256(d.scratch.as_mut_ptr().add(i).cast(), rounded);
                let dst = d.small.as_mut_ptr().add(y / 2 * HALF + k * 4);
                // Keep the scalar top-left, top-right, bottom-left, bottom-right order.
                let sum = if y % 2 == 0 {
                    even
                } else {
                    _mm_add_ps(_mm_loadu_ps(dst), even)
                };
                _mm_storeu_ps(dst, _mm_add_ps(sum, odd));
            }
        }
        clear_hud(y, &mut d.red[y * W..(y + 1) * W]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_rgb_values_match_scalar_planes() {
        if !is_x86_feature_detected!("avx2") {
            return;
        }
        let new = || Detector::new(&[0; 1080], &[0; 1080]).unwrap();
        let (mut scalar, mut simd) = (new(), new());
        let mut data = vec![[0; 4]; W * H];
        // Cycle all colors through rows untouched by HUD masking.
        for base in (0..1_i32 << 24).step_by((515 - super::super::TOP) * W) {
            for (i, p) in data.iter_mut().enumerate() {
                *p = ((base + i as i32 - (super::super::TOP * W) as i32) as u32)
                    .wrapping_mul(0x0060_9d3d)
                    .to_le_bytes();
            }
            scalar.extract(&data);
            // SAFETY: checked AVX2 above.
            unsafe { extract(&mut simd, &data) };
            assert_eq!(scalar.scratch, simd.scratch);
            assert_eq!(scalar.red, simd.red);
            for (a, b) in scalar
                .ring
                .iter()
                .chain(&scalar.small)
                .zip(simd.ring.iter().chain(&simd.small))
            {
                assert_eq!(a.to_bits(), b.to_bits());
            }
        }
    }
}
