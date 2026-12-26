use std::arch::x86_64::*;

/// SAFETY: AVX-512 BW and VBMI, disjoint or identical src and dst of len bytes.
/// The 256-byte table is disjoint from dst.
#[target_feature(enable = "avx512vbmi,avx512bw")]
pub(super) unsafe fn translate(src: *const u8, table: &[u8; 256], dst: *mut u8, len: usize) {
    // SAFETY: four loads of exactly 64 bytes. An incomplete final block
    // masks both the load and store. Input may be overwritten in place.
    unsafe {
        let a = _mm512_loadu_si512(table.as_ptr().cast());
        let b = _mm512_loadu_si512(table.as_ptr().add(64).cast());
        let c = _mm512_loadu_si512(table.as_ptr().add(128).cast());
        let d = _mm512_loadu_si512(table.as_ptr().add(192).cast());
        for i in (0..len).step_by(64) {
            let mask = u64::MAX >> (64 - (len - i).min(64));
            let x = _mm512_maskz_loadu_epi8(mask, src.add(i).cast());
            let lo = _mm512_permutex2var_epi8(a, x, b);
            let hi = _mm512_permutex2var_epi8(c, x, d);
            let y = _mm512_mask_blend_epi8(_mm512_movepi8_mask(x), lo, hi);
            _mm512_mask_storeu_epi8(dst.add(i).cast(), mask, y);
        }
    }
}
