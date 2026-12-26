//! AVX2 and AVX-512 kernels for the desktop detector.
use super::{Detector, H, HALF, SCALES, Template, W, clear_hud};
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

// Both templates of a scale cover exactly the same pixels. Compute the
// moments once but emit scores in original order (all miss, then all hit).
type Scores = [f64; 2 * SCALES.len()];
type Moments = (u32, u32, u32, u32);

pub(super) fn scores(templates: &[Template], hp: &[u8], center: usize) -> Scores {
    let mut scores = [0.; 2 * SCALES.len()];
    for i in 0..SCALES.len() {
        let j = i + SCALES.len();
        let (a, b) = (&templates[i], &templates[j]);
        let start = center - a.height / 2 * W - a.width / 2;
        let data = &hp[start..];
        let width = a.width;
        assert!((16..=48).contains(&width) && (1..=48).contains(&a.height));
        assert_eq!((width, a.height), (b.width, b.height));
        assert_eq!(a.weights.len(), width * a.height);
        assert_eq!(b.weights.len(), width * a.height);
        assert!(data.len() >= (a.height - 1) * W + width);
        let (sum, squares, miss, hit) =
            if is_x86_feature_detected!("avx512vnni") && is_x86_feature_detected!("avx512bw") {
                // SAFETY: features and both row extents checked above.
                unsafe { vnni(data, a, b) }
            } else if is_x86_feature_detected!("avx2") {
                // SAFETY: features and both row extents checked above.
                unsafe { avx2(data, a, b) }
            } else {
                return std::array::from_fn(|k| templates[k].correlation(hp, center));
            };
        scores[i] = a.score(sum, squares, miss);
        scores[j] = b.score(sum, squares, hit);
    }
    scores
}

// SAFETY: callers validate matching tightly packed templates and an image
// patch of the same extent, with 16..=48 columns and at most 48 rows.
#[target_feature(enable = "avx512vnni,avx512bw")]
unsafe fn vnni(data: &[u8], a: &Template, b: &Template) -> Moments {
    let mask = (1u64 << a.width) - 1;
    let zero = _mm512_setzero_si512();
    let (mut sum, mut squares, mut miss, mut hit) = (zero, zero, zero, zero);
    let bias = _mm512_set1_epi8(-128);
    for y in 0..a.height {
        // SAFETY: only the low width bytes are accessed, even on the final row.
        let (p, m, h) = unsafe {
            (
                _mm512_maskz_loadu_epi8(mask, data.as_ptr().add(y * W).cast()),
                _mm512_maskz_loadu_epi8(mask, a.weights.as_ptr().add(y * a.width).cast()),
                _mm512_maskz_loadu_epi8(mask, b.weights.as_ptr().add(y * a.width).cast()),
            )
        };
        // dpbusd takes a signed second operand. XOR maps u to u-128.
        // Restore the common 128*sum after reduction. Even the full
        // unsigned result fits i32 (48*48*255*255).
        sum = _mm512_dpbusd_epi32(sum, p, _mm512_set1_epi8(1));
        squares = _mm512_dpbusd_epi32(squares, p, _mm512_xor_si512(p, bias));
        miss = _mm512_dpbusd_epi32(miss, p, _mm512_xor_si512(m, bias));
        hit = _mm512_dpbusd_epi32(hit, p, _mm512_xor_si512(h, bias));
    }
    let sum = _mm512_reduce_add_epi32(sum);
    let restore = |v| (_mm512_reduce_add_epi32(v) + 128 * sum) as u32;
    (sum as u32, restore(squares), restore(miss), restore(hit))
}

// Widen before multiplication to
// avoid signed byte products and saturating pair sums.
#[target_feature(enable = "avx2")]
fn avx2(data: &[u8], a: &Template, b: &Template) -> Moments {
    let zero = _mm256_setzero_si256();
    let (mut sum, mut squares, mut miss, mut hit) = (zero, zero, zero, zero);
    let width = a.width;
    let tail = (width - 1) % 16 + 1;
    let last = _mm_cmpgt_epi8(
        _mm_setr_epi8(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16),
        _mm_set1_epi8((16 - tail) as i8),
    );
    let weights = a
        .weights
        .chunks_exact(width)
        .zip(b.weights.chunks_exact(width));
    for (row, (m, h)) in data.chunks(W).zip(weights) {
        // All 16-byte blocks end within width. Mask repeated pixels
        // from the overlapping final block before accumulating.
        let mut block = |x: usize, mask| {
            let load = |s: &[u8]| {
                let bytes: [u8; 16] = s[x..x + 16].try_into().unwrap();
                // SAFETY: both are 16 bytes and all bit patterns are valid.
                unsafe { std::mem::transmute::<[u8; 16], __m128i>(bytes) }
            };
            let p = _mm256_cvtepu8_epi16(_mm_and_si128(load(row), mask));
            let m = _mm256_cvtepu8_epi16(load(m));
            let h = _mm256_cvtepu8_epi16(load(h));
            sum = _mm256_add_epi32(sum, _mm256_madd_epi16(p, _mm256_set1_epi16(1)));
            squares = _mm256_add_epi32(squares, _mm256_madd_epi16(p, p));
            miss = _mm256_add_epi32(miss, _mm256_madd_epi16(p, m));
            hit = _mm256_add_epi32(hit, _mm256_madd_epi16(p, h));
        };
        if width > 16 {
            block(0, _mm_set1_epi8(-1));
        }
        if width > 32 {
            block(16, _mm_set1_epi8(-1));
        }
        block(width - 16, last);
    }
    let reduce = |v| {
        let halves = _mm_add_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
        let pairs = _mm_add_epi32(halves, _mm_srli_si128::<8>(halves));
        _mm_cvtsi128_si32(_mm_add_epi32(pairs, _mm_srli_si128::<4>(pairs))) as u32
    };
    (reduce(sum), reduce(squares), reduce(miss), reduce(hit))
}

// Let LLVM widen the independent columns while retaining tap order.
#[target_feature(enable = "avx512f,avx2")]
pub(super) fn filter_wide(d: &mut Detector) {
    d.filter(|line, white, a, b| {
        interior(line, white, a, b);
        true
    })
}

#[target_feature(enable = "avx2")]
pub(super) fn filter(d: &mut Detector) {
    d.filter(|line, white, a, b| {
        interior(line, white, a, b);
        true
    })
}

// Process eight adjacent pairs. The caller handles the two border pairs.
#[target_feature(enable = "avx2")]
fn interior(line: &mut [u8; W], white: &[u32; W], a: &[f32; HALF], b: &[f32; HALF]) {
    // Repeat the last few pairs so the final vector ends at HALF - 2.
    for start in (1..HALF - 1).step_by(8) {
        let i = start.min(HALF - 9);
        // SAFETY: 1 <= i <= HALF-9, so the eight lanes and both
        // neighbors fit the half rows. The full rows cover 2*i..2*i+16.
        unsafe {
            let load = |row: &[f32; HALF], j| _mm256_loadu_ps(row.as_ptr().add(j));
            let center = _mm256_mul_ps(load(a, i), _mm256_set1_ps(9.));
            let adjacent = load(b, i);
            let bg = |j| {
                let side = _mm256_mul_ps(_mm256_add_ps(load(a, j), adjacent), _mm256_set1_ps(3.));
                _mm256_mul_ps(
                    _mm256_add_ps(_mm256_add_ps(center, side), load(b, j)),
                    _mm256_set1_ps(1. / 16.),
                )
            };
            let left = bg(i - 1);
            let right = bg(i + 1);
            let lo = _mm256_unpacklo_ps(left, right);
            let hi = _mm256_unpackhi_ps(left, right);
            let diff = |x, bg| {
                // White is in 0..=25500, and the background is nonnegative.
                let w = _mm256_loadu_si256(white.as_ptr().add(x).cast());
                _mm256_cvttps_epi32(_mm256_sub_ps(
                    _mm256_div_ps(_mm256_cvtepi32_ps(w), _mm256_set1_ps(100.)),
                    bg,
                ))
            };
            let first = diff(2 * i, _mm256_permute2f128_ps::<0x20>(lo, hi));
            let second = diff(2 * i + 8, _mm256_permute2f128_ps::<0x31>(lo, hi));
            let words = _mm256_permute4x64_epi64::<0xd8>(_mm256_packs_epi32(first, second));
            let bytes = _mm_packus_epi16(
                _mm256_castsi256_si128(words),
                _mm256_extracti128_si256::<1>(words),
            );
            _mm_storeu_si128(line.as_mut_ptr().add(2 * i).cast(), bytes);
        }
    }
}

// Collect bright pixels once per row. Drain low bits first to retain
// left-to-right tie order. Candidate windows clip both margins.
pub(super) fn edges(line: &[u8], minimum: u8) -> impl Iterator<Item = usize> {
    let masks = if is_x86_feature_detected!("avx2") {
        // SAFETY: runtime check above.
        unsafe { bright(line, minimum) }
    } else {
        let mut masks = [0u32; W / 32];
        for (i, &v) in line.iter().enumerate() {
            masks[i / 32] |= u32::from(v >= minimum) << (i % 32);
        }
        masks
    };
    masks.into_iter().enumerate().flat_map(|(i, mut mask)| {
        std::iter::from_fn(move || {
            if mask == 0 {
                return None;
            }
            let x = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            Some(i * 32 + x)
        })
    })
}

#[target_feature(enable = "avx2")]
fn bright(line: &[u8], minimum: u8) -> [u32; W / 32] {
    let mut masks = [0; W / 32];
    for (mask, chunk) in masks.iter_mut().zip(line.as_chunks::<32>().0) {
        // SAFETY: load exactly one 32-byte chunk.
        let v = unsafe { _mm256_loadu_si256(chunk.as_ptr().cast()) };
        *mask = _mm256_movemask_epi8(_mm256_cmpeq_epi8(
            v,
            _mm256_max_epu8(v, _mm256_set1_epi8(minimum as i8)),
        )) as u32;
    }
    masks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_scans_preserve_thresholds_and_order() {
        for offset in 0..64 {
            let row: [u8; W] =
                std::array::from_fn(|i| [0, 7, 8, 9, 23, 24, 25, 255][(i + offset) % 8]);
            assert!(edges(&row, 8).eq((0..W).filter(|&x| row[x] >= 8)));
            assert!(edges(&row, 24).eq((0..W).filter(|&x| row[x] >= 24)));
            let mut red = [false; 256];
            for i in [offset, offset + 64, offset + 128, 255] {
                red[i] = true;
            }
            for start in 0..=red.len() {
                let tail = &red[start..];
                assert_eq!(super::super::next_red(tail), tail.iter().position(|&v| v));
            }
        }
    }

    #[test]
    fn paired_scores_keep_scalar_bits_and_template_order() {
        let pattern =
            |seed: usize| std::array::from_fn::<_, 1080, _>(|i| ((i * seed + i / 17) % 166) as u8);
        let d = Detector::new(&pattern(37), &pattern(59)).unwrap();
        let mut pixels: Vec<_> = (0..W * H)
            .map(|i| (i as u32).wrapping_mul(0x9e3779b9).to_be_bytes()[0])
            .collect();
        for _ in 0..2 {
            for y in [90, 515, 633, H - 22] {
                for x in [18, 19, 31, 32, 63, 64, 639, W - 19] {
                    let i = y * W + x;
                    let actual = scores(&d.templates, &pixels, i);
                    for (t, v) in d.templates.iter().zip(actual) {
                        assert_eq!(v.to_bits(), t.correlation(&pixels, i).to_bits());
                    }
                }
            }
            pixels.fill(255);
        }
    }

    #[test]
    fn filters_preserve_scalar_taps_and_highpass_at_borders() {
        if !is_x86_feature_detected!("avx2") {
            return;
        }
        let mut d = Detector::new(&[0; 1080], &[0; 1080]).unwrap();
        let data: Vec<_> = (0..W * H)
            .map(|i| (i as u32).wrapping_mul(0x9e3779b9).to_le_bytes())
            .collect();
        d.extract(&data);
        let input = d.small.clone();
        d.filter(|_, _, _, _| false);
        let expected = (d.blurred.clone(), d.small.clone(), d.highpass.clone());
        for wide in [false, true] {
            d.small.copy_from_slice(&input);
            d.highpass.fill(255);
            if wide {
                if !is_x86_feature_detected!("avx512f") {
                    continue;
                }
                // SAFETY: AVX2 and AVX-512F checked above.
                unsafe { filter_wide(&mut d) };
            } else {
                // SAFETY: AVX2 checked above.
                unsafe { filter(&mut d) };
            }
            assert_eq!(d.blurred, expected.0);
            assert_eq!(d.small, expected.1);
            assert_eq!(d.highpass, expected.2);
        }
    }

    #[test]
    fn paired_moments_match_scalar_at_every_scale_and_alignment() {
        let noise: Vec<u8> = (0..W * 42).map(|i| (i * 107 + i / 29) as u8).collect();
        let solid = vec![255; noise.len()];
        let a = std::array::from_fn(|i| (i * 31 % 16) as u8);
        let b = std::array::from_fn(|i| (i * 13 % 16) as u8);
        for scale in SCALES {
            let (a, b) = (Template::new(&a, scale), Template::new(&b, scale));
            for pixels in [&noise, &solid] {
                let last = pixels.len() - (a.height - 1) * W - a.width;
                for offset in 0..64 {
                    let start = last - offset;
                    let (sum, squares, miss) = a.moments(pixels, start);
                    let expected = (sum, squares, miss, b.moments(pixels, start).2);
                    // SAFETY: runtime checks below, matching templates and
                    // last is the final legal patch start for both.
                    if is_x86_feature_detected!("avx2") {
                        assert_eq!(unsafe { avx2(&pixels[start..], &a, &b) }, expected);
                    }
                    if is_x86_feature_detected!("avx512vnni")
                        && is_x86_feature_detected!("avx512bw")
                    {
                        assert_eq!(unsafe { vnni(&pixels[start..], &a, &b) }, expected);
                    }
                }
            }
        }
    }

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
