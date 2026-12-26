use super::{Conv, Tile};
use std::arch::x86_64::*;

/// Eight consecutive pixels by sixteen output channels.
/// SAFETY: caller selected AVX-512 VNNI/BW and provided one full tile.
#[target_feature(enable = "avx512vnni,avx512bw,avx512vl")]
pub(super) unsafe fn vnni(c: &Conv, patch: &[u8], mut out: Tile<'_>) {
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
            let out = match &mut out {
                Tile::Pixels(dst) => dst,
                Tile::Tokens(scales, dst) => {
                    for (p, (&factor, sum)) in scales.iter().zip(sums).enumerate() {
                        let v = _mm512_mul_ps(_mm512_cvtepi32_ps(sum), scale);
                        let v = _mm512_mul_ps(v, _mm512_set1_ps(factor));
                        _mm512_mask_storeu_ps(dst.as_mut_ptr().add(p * c.outputs + o), mask, v);
                    }
                    continue;
                }
            };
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

// SAFETY: the caller checks AVX2. The AVX-VNNI variant additionally checks
// AVX-VNNI before passing the non-saturating dot product.
#[inline(always)]
unsafe fn ymm(
    c: &Conv,
    patch: &[u8],
    mut out: Tile<'_>,
    dot: impl Fn(__m256i, __m256i, __m256i) -> __m256i,
) {
    let depth = c.depth();
    // SAFETY: as for the 512-bit kernel. Each group of sixteen channels
    // contains two contiguous halves of 32 bytes per four inputs.
    unsafe {
        let zero = _mm256_set1_epi32(c.zero as i32);
        for o in (0..c.outputs).step_by(8) {
            let mut sums = [_mm256_loadu_si256(c.bias.as_ptr().add(o).cast()); 8];
            let weights = c.weights.as_ptr().add((o & !15) * depth + (o % 16) * 4);
            for k in (0..depth).step_by(4) {
                let w = _mm256_loadu_si256(weights.add(k * 16).cast());
                for (p, sum) in sums.iter_mut().enumerate() {
                    let input = patch
                        .as_ptr()
                        .add(p * depth + k)
                        .cast::<i32>()
                        .read_unaligned();
                    *sum = dot(*sum, _mm256_set1_epi32(input), w);
                }
            }
            let scale = _mm256_loadu_ps(c.scale.as_ptr().add(o));
            let channels = (c.outputs - o).min(8);
            let out = match &mut out {
                Tile::Pixels(dst) => dst,
                Tile::Tokens(scales, dst) => {
                    for (p, (&factor, sum)) in scales.iter().zip(sums).enumerate() {
                        let v = _mm256_mul_ps(_mm256_cvtepi32_ps(sum), scale);
                        let v = _mm256_mul_ps(v, _mm256_set1_ps(factor));
                        let offset = p * c.outputs + o;
                        if channels == 8 {
                            _mm256_storeu_ps(dst.as_mut_ptr().add(offset), v);
                        } else {
                            let mut tail = [0.; 8];
                            _mm256_storeu_ps(tail.as_mut_ptr(), v);
                            dst[offset..offset + channels].copy_from_slice(&tail[..channels]);
                        }
                    }
                    continue;
                }
            };
            for (p, sum) in sums.into_iter().enumerate() {
                let v = _mm256_mul_ps(_mm256_cvtepi32_ps(sum), scale);
                let bounded = _mm256_min_ps(
                    _mm256_set1_ps(255.),
                    _mm256_max_ps(_mm256_set1_ps(-255.), v),
                );
                let rounded =
                    _mm256_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(bounded);
                let q = _mm256_add_epi32(_mm256_cvttps_epi32(rounded), zero);
                let halves =
                    _mm_packs_epi32(_mm256_castsi256_si128(q), _mm256_extracti128_si256::<1>(q));
                let bytes = _mm_cvtsi128_si64(_mm_packus_epi16(halves, halves)).to_le_bytes();
                let offset = p * c.outputs + o;
                out[offset..offset + channels].copy_from_slice(&bytes[..channels]);
            }
        }
    }
}

#[target_feature(enable = "avx2,avxvnni")]
pub(super) unsafe fn avx_vnni(c: &Conv, patch: &[u8], out: Tile<'_>) {
    // SAFETY: dispatch checked the feature and all tile lengths.
    unsafe {
        ymm(c, patch, out, |sum, a, b| {
            _mm256_dpbusd_avx_epi32(sum, a, b)
        })
    }
}

#[target_feature(enable = "avx2")]
pub(super) unsafe fn avx2(c: &Conv, patch: &[u8], out: Tile<'_>) {
    // SAFETY: dispatch checked AVX2 and all tile lengths.
    unsafe {
        ymm(c, patch, out, |sum, a, b| {
            // VPMADDUBSW saturates each i16 pair. Split off the top bit
            // before multiplication to keep both halves in [-32768, 32767].
            let top = _mm256_and_si256(a, _mm256_set1_epi8(-128));
            let low = _mm256_xor_si256(a, top);
            let products = |v| _mm256_madd_epi16(_mm256_maddubs_epi16(v, b), _mm256_set1_epi16(1));
            _mm256_add_epi32(sum, _mm256_add_epi32(products(low), products(top)))
        })
    }
}
