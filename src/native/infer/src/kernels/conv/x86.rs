use crate::op::Conv;
use std::arch::x86_64::*;

/// Eight consecutive pixels by sixteen output channels.
/// SAFETY: caller selected AVX-512 VNNI/BW and provided one full tile.
#[target_feature(enable = "avx512vnni,avx512bw,avx512vl")]
pub(super) unsafe fn vnni(c: &Conv, patch: &[u8], out: &mut [u8]) {
    let depth = c.depth();
    let zero = _mm512_set1_epi32(c.zero as i32);
    // SAFETY: constants are padded to O=16, K=4. A block reads 16*depth
    // packed bytes. Each pixel reads depth bytes and writes at most O.
    unsafe {
        for o in (0..c.outputs).step_by(16) {
            let bias = _mm512_loadu_si512(c.bias.as_ptr().add(o).cast());
            let mut sums = [bias; 8];
            let weights = c.weights.as_ptr().add(o * depth);
            for k in (0..depth).step_by(4) {
                let w = _mm512_loadu_si512(weights.add(k * 16).cast());
                for (p, sum) in sums.iter_mut().enumerate() {
                    let a = patch
                        .as_ptr()
                        .add(p * depth + k)
                        .cast::<i32>()
                        .read_unaligned();
                    *sum = _mm512_dpbusd_epi32(*sum, _mm512_set1_epi32(a), w);
                }
            }
            let scale = _mm512_loadu_ps(c.scale.as_ptr().add(o));
            let mask = u16::MAX >> (16 - (c.outputs - o).min(16));
            for (p, sum) in sums.into_iter().enumerate() {
                let scaled = _mm512_mul_ps(_mm512_cvtepi32_ps(sum), scale);
                let v = _mm512_add_epi32(
                    _mm512_cvt_roundps_epi32::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(
                        _mm512_min_ps(
                            _mm512_set1_ps(255.),
                            _mm512_max_ps(_mm512_set1_ps(-255.), scaled),
                        ),
                    ),
                    zero,
                );
                let clipped = _mm512_max_epi32(v, _mm512_setzero_si512());
                let bytes = _mm512_cvtusepi32_epi8(clipped);
                _mm_mask_storeu_epi8(out.as_mut_ptr().add(p * c.outputs + o).cast(), mask, bytes);
            }
        }
    }
}
