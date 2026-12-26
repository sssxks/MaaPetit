//! Expand 16 interleaved BGRA pixels to 20. Keep the same two integer
//! truncations as the scalar and NEON paths, including at the cropped edges.
use super::{LINE, ONE, taps};
use std::arch::x86_64::*;

pub(super) type Row = [u16; LINE];

#[inline]
#[target_feature(enable = "avx2")]
fn four<const ORDER: i32>(src: &[u8], weights: __m256i) -> __m256i {
    // SAFETY: two overlapping four-pixel loads within a five-pixel slice.
    let pixels = src.first_chunk::<20>().unwrap();
    let (a, b) = unsafe {
        (
            _mm_loadu_si128(pixels.as_ptr().cast()),
            _mm_loadu_si128(pixels.as_ptr().add(4).cast()),
        )
    };
    let expand = |p| _mm256_cvtepu8_epi16(_mm_shuffle_epi32::<ORDER>(p));
    let a = expand(a);
    let b = expand(b);
    // (2048*a + (b-a)*w) >> 4. Bias b-a by 256 to use unsigned
    // mulhi with w<<5, then subtract 16*w. The result is in 0..=32640.
    let diff = _mm256_sub_epi16(b, a);
    let positive = _mm256_xor_si256(_mm256_slli_epi16::<7>(diff), _mm256_set1_epi16(i16::MIN));
    let blend = _mm256_mulhi_epu16(positive, weights);
    _mm256_add_epi16(
        blend,
        _mm256_sub_epi16(_mm256_slli_epi16::<7>(a), _mm256_srli_epi16::<1>(weights)),
    )
}

#[target_feature(enable = "avx2")]
pub(super) fn horizontal(src: &[u8; LINE], dst: &mut Row) {
    let weight = |i| ((u64::from(taps(i, 1024).2) << 5) * 0x0001_0001_0001_0001) as i64;
    let weights = |i| _mm256_setr_epi64x(weight(i), weight(i + 1), weight(i + 2), weight(i + 3));
    let (a, b, c, d, e) = (weights(0), weights(4), weights(8), weights(12), weights(16));
    for (k, block) in dst.as_chunks_mut::<80>().0.iter_mut().enumerate() {
        // At each group boundary one source column is repeated. The first
        // and last row taps fall one column outside the center crop.
        let p = &src[4 * (127 + 16 * k)..][..72];
        let channels = [
            four::<0xe4>(p, a),
            four::<0x90>(&p[16..], b),
            four::<0x94>(&p[28..], c),
            four::<0xa4>(&p[40..], d),
            four::<0xe4>(&p[52..], e),
        ];
        for (out, data) in block.as_chunks_mut::<16>().0.iter_mut().zip(channels) {
            // SAFETY: each 32-byte destination lies inside this output group.
            unsafe { _mm256_storeu_si256(out.as_mut_ptr().cast(), data) };
        }
    }
    for c in 0..4 {
        dst[c] = u16::from(src[128 * 4 + c]) << 7;
        dst[LINE - 4 + c] = u16::from(src[1151 * 4 + c]) << 7;
    }
}

#[target_feature(enable = "avx2")]
pub(super) fn vertical(a: &Row, b: &Row, w: u32, dst: &mut [u8; LINE]) {
    let top = _mm256_set1_epi16((ONE - w) as i16);
    let bottom = _mm256_set1_epi16(w as i16);
    for (k, out) in dst.as_chunks_mut::<32>().0.iter_mut().enumerate() {
        let mix = |i: usize| {
            // SAFETY: each half of this 32-byte output corresponds to 16
            // u16 lanes in the same position in both input rows.
            let (x, y) = unsafe {
                (
                    _mm256_loadu_si256(a.as_ptr().add(i).cast()),
                    _mm256_loadu_si256(b.as_ptr().add(i).cast()),
                )
            };
            let sum = _mm256_add_epi16(_mm256_mulhi_epu16(x, top), _mm256_mulhi_epu16(y, bottom));
            _mm256_srli_epi16::<2>(_mm256_add_epi16(sum, _mm256_set1_epi16(2)))
        };
        let bgra =
            _mm256_permute4x64_epi64::<0xd8>(_mm256_packus_epi16(mix(k * 32), mix(k * 32 + 16)));
        let pixels = _mm256_or_si256(bgra, _mm256_set1_epi32(-16777216));
        // SAFETY: out is exactly 32 bytes.
        unsafe { _mm256_storeu_si256(out.as_mut_ptr().cast(), pixels) };
    }
}
