//! Quantized NHWC depthwise convolution. Adjacent lanes are independent channels.
use crate::op::Depthwise;

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
mod arm;

#[inline(always)]
fn block<const N: usize, const T: usize>(
    c: &Depthwise,
    channel: usize,
    pixels: &[&[u8]; T],
    out: &mut [u8],
) {
    let mut sums = [0i32; N];
    sums.copy_from_slice(&c.bias[channel..channel + N]);
    for (tap, &src) in pixels.iter().enumerate() {
        let weights = &c.weights[tap * c.bias.len()..];
        // Missing pixels represent real zero and contribute nothing.
        if src.is_empty() {
            continue;
        }
        let values = &src[channel..channel + N];
        let weights = &weights[channel..channel + N];
        for k in 0..N {
            sums[k] += (values[k] as i32 - c.input_zero as i32) * (weights[k] as i8 as i32);
        }
    }
    let scale = &c.scale[channel..channel + N];
    for j in 0..N {
        out[j] = ((sums[j] as f32 * scale[j]).round_ties_even() + c.zero as f32) as u8;
    }
}

#[inline(always)]
fn rows<const T: usize>(
    c: &Depthwise,
    sx: usize,
    src: &[u8],
    dims: &[usize],
    start: usize,
    dst: &mut [u8],
    process: impl Fn(&Depthwise, &[&[u8]; T], &mut [[u8; 16]]),
) {
    let (h, w, channels) = (dims[1], dims[2], dims[3]);
    let output_width = w.div_ceil(sx);
    let kw = if T == 9 { 3 } else { 7 };
    let kh = T / kw;
    for (i, out) in dst.chunks_exact_mut(channels).enumerate() {
        let y = ((i + start) / output_width) * c.stride;
        let x = ((i + start) % output_width) * sx;
        let pixels = std::array::from_fn(|k| {
            let r = (y + k / kw).wrapping_sub(kh / 2);
            let col = (x + k % kw).wrapping_sub(kw / 2);
            if r >= h || col >= w {
                return &src[..0];
            }
            let index = (r * w + col) * channels;
            &src[index..index + channels]
        });
        let (blocks, tail) = out.as_chunks_mut::<16>();
        process(c, &pixels, blocks);
        let base = blocks.len() * 16;
        let (middle, rest) = tail.as_chunks_mut::<8>();
        if let Some(row) = middle.first_mut() {
            block::<8, T>(c, base, &pixels, row);
        }
        for (j, row) in rest.chunks_mut(1).enumerate() {
            block::<1, T>(c, j + base + middle.len() * 8, &pixels, row);
        }
    }
}

pub(crate) fn depthwise(
    c: &Depthwise,
    sx: usize,
    src: &[u8],
    dims: &[usize],
    start: usize,
    dst: &mut [u8],
) {
    match c.weights.len() / dims[3] {
        7 => run::<7>(c, sx, src, dims, start, dst),
        9 => run::<9>(c, sx, src, dims, start, dst),
        49 => run::<49>(c, sx, src, dims, start, dst),
        _ => unreachable!("validated depthwise footprint"),
    }
}

fn run<const T: usize>(
    c: &Depthwise,
    sx: usize,
    src: &[u8],
    dims: &[usize],
    start: usize,
    dst: &mut [u8],
) {
    // All SIMD lanes correspond to channels within one pixel. Check all
    // backing arrays once, including when testing a kernel outside a session.
    let channels = dims[3];
    assert_eq!(
        (c.bias.len(), c.weights.len(), c.scale.len()),
        (channels, T * channels, channels)
    );
    #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
    if T == 9 && channels.is_multiple_of(16) && std::arch::is_aarch64_feature_detected!("dotprod") {
        // SAFETY: runtime CPU and complete-block checks above. Parameter
        // lengths were checked against T and channels, strides by the model.
        unsafe {
            match sx {
                1 => return arm::dot::<1>(c, src, dims, start, dst),
                2 => return arm::dot::<2>(c, src, dims, start, dst),
                _ => unreachable!("validated horizontal stride"),
            }
        }
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return rows::<T>(c, sx, src, dims, start, dst, |c, p, b| {
            // SAFETY: verified NEON and channel bounds, rows supplies full blocks.
            unsafe { neon(c, p, b) }
        });
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx512bw") && is_x86_feature_detected!("avx512f") {
        return rows::<T>(c, sx, src, dims, start, dst, |c, p, b| {
            // SAFETY: verified ISA and channel bounds, rows supplies full blocks.
            unsafe { avx512(c, p, b) }
        });
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: runtime dispatch verified AVX2. All memory accesses are checked.
        return unsafe { avx2::<T>(c, sx, src, dims, start, dst) };
    }
    rows::<T>(c, sx, src, dims, start, dst, portable)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn avx2<const T: usize>(
    c: &Depthwise,
    sx: usize,
    src: &[u8],
    dims: &[usize],
    start: usize,
    dst: &mut [u8],
) {
    rows::<T>(c, sx, src, dims, start, dst, portable)
}

#[inline(always)]
fn portable<const T: usize>(c: &Depthwise, pixels: &[&[u8]; T], blocks: &mut [[u8; 16]]) {
    for (j, row) in blocks.iter_mut().enumerate() {
        block::<16, T>(c, j * 16, pixels, row);
    }
}

// SAFETY: the dispatcher checks CPU features and passes only complete blocks.
// For tap t the weights contain channels bytes, as does each non-empty pixel.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn avx512<const T: usize>(c: &Depthwise, pixels: &[&[u8]; T], blocks: &mut [[u8; 16]]) {
    use std::arch::x86_64::*;
    let input = _mm512_set1_epi32(c.input_zero as i32);
    let zero = _mm512_set1_epi32(c.zero as i32);
    for (i, out) in blocks.iter_mut().enumerate() {
        let channel = i * 16;
        // SAFETY: see the enclosing function's tile contract.
        unsafe {
            let mut sum = _mm512_loadu_si512(c.bias.as_ptr().add(channel).cast());
            for (tap, &src) in pixels.iter().enumerate() {
                if src.is_empty() {
                    continue;
                }
                let x = _mm_loadu_si128(src.as_ptr().add(channel).cast());
                let w =
                    _mm_loadu_si128(c.weights.as_ptr().add(tap * c.bias.len() + channel).cast());
                let v = _mm512_sub_epi32(_mm512_cvtepu8_epi32(x), input);
                sum = _mm512_add_epi32(sum, _mm512_mullo_epi32(v, _mm512_cvtepi8_epi32(w)));
            }
            let scale = _mm512_loadu_ps(c.scale.as_ptr().add(channel));
            let v = _mm512_mul_ps(_mm512_cvtepi32_ps(sum), scale);
            let clipped = _mm512_min_ps(
                _mm512_set1_ps(255.),
                _mm512_max_ps(_mm512_set1_ps(-255.), v),
            );
            let rounded = _mm512_cvt_roundps_epi32::<
                { _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC },
            >(clipped);
            let q = _mm512_max_epi32(_mm512_setzero_si512(), _mm512_add_epi32(rounded, zero));
            _mm_storeu_si128(out.as_mut_ptr().cast(), _mm512_cvtusepi32_epi8(q));
        }
    }
}

// SAFETY: same complete-block contract as the AVX-512 kernel.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn neon<const T: usize>(c: &Depthwise, pixels: &[&[u8]; T], blocks: &mut [[u8; 16]]) {
    use core::arch::aarch64::*;
    let z = vdup_n_u8(c.input_zero);
    let zero = vdupq_n_s32(c.zero as i32);
    for (i, out) in blocks.iter_mut().enumerate() {
        let channel = i * 16;
        // SAFETY: all loads and stores stay within sixteen validated channels.
        unsafe {
            let mut s = vld1q_s32_x4(c.bias.as_ptr().add(channel));
            for (tap, &src) in pixels.iter().enumerate() {
                if src.is_empty() {
                    continue;
                }
                let x = vld1q_u8(src.as_ptr().add(channel));
                let w = vld1q_s8(c.weights.as_ptr().add(tap * c.bias.len() + channel).cast());
                let lo = vreinterpretq_s16_u16(vsubl_u8(vget_low_u8(x), z));
                let hi = vreinterpretq_s16_u16(vsubl_u8(vget_high_u8(x), z));
                let a = vmovl_s8(vget_low_s8(w));
                let b = vmovl_high_s8(w);
                s.0 = vmlal_s16(s.0, vget_low_s16(lo), vget_low_s16(a));
                s.1 = vmlal_high_s16(s.1, lo, a);
                s.2 = vmlal_s16(s.2, vget_low_s16(hi), vget_low_s16(b));
                s.3 = vmlal_high_s16(s.3, hi, b);
            }
            let narrow = |v, j| {
                let scale = vld1q_f32(c.scale.as_ptr().add(channel + j));
                vqmovn_s32(vqaddq_s32(
                    zero,
                    vcvtnq_s32_f32(vmulq_f32(vcvtq_f32_s32(v), scale)),
                ))
            };
            let a = vqmovun_s16(vcombine_s16(narrow(s.0, 0), narrow(s.1, 4)));
            let b = vqmovun_s16(vcombine_s16(narrow(s.2, 8), narrow(s.3, 12)));
            vst1q_u8(out.as_mut_ptr(), vcombine_u8(a, b));
        }
    }
}

#[test]
fn image_edges_and_channel_tails_use_real_zero() {
    for stride in [1, 2] {
        let c = Depthwise {
            stride,
            input_zero: 128,
            zero: 100,
            weights: vec![255; 9 * 19],
            bias: vec![4; 19],
            scale: vec![0.5; 19],
        };
        let mut x = vec![130; 3 * 5 * 19];
        x[2 * 19 + 18] = 138;
        let mut y = vec![0; 3usize.div_ceil(stride) * 5usize.div_ceil(stride) * 19];
        for (i, part) in y.chunks_mut(2 * 19).enumerate() {
            depthwise(&c, c.stride, &x, &[1, 3, 5, 19], 2 * i, part);
        }
        assert_eq!(y[0], 98);
        let mid = 2 / stride * 19;
        assert_eq!(y[mid], 96);
        assert_eq!(y[mid + 18], 92);
        assert_eq!(*y.last().unwrap(), 98);
    }
}

#[test]
fn all_block_sizes_preserve_signed_products_at_borders() {
    for channels in [3, 8, 17, 24, 32, 47, 96] {
        for stride in [1, 2] {
            let c = Depthwise {
                stride,
                input_zero: 173,
                zero: 117,
                weights: (0..9 * channels).map(|i| (i * 157) as u8).collect(),
                bias: (0..channels).map(|i| i as i32 - 87).collect(),
                scale: (0..channels).map(|i| (i + 1) as f32 * 0.0002).collect(),
            };
            let x: Vec<_> = (0..13 * 7 * channels)
                .map(|i| (i * 137 + 29) as u8)
                .collect();
            let dims = [1, 13, 7, channels];
            let mut actual = vec![0; 13usize.div_ceil(stride) * 7usize.div_ceil(stride) * channels];
            let mut expected = actual.clone();
            rows::<9>(&c, c.stride, &x, &dims, 0, &mut expected, portable);
            for (i, p) in actual.chunks_mut(5 * channels).enumerate() {
                depthwise(&c, c.stride, &x, &dims, i * 5, p);
            }
            assert_eq!(actual, expected);
        }
    }
}
#[test]
fn paired_columns_match_scalar_across_worker_splits() {
    for (w, h, channels) in [
        (1usize, 2usize, 16usize),
        (4, 5, 16),
        (9, 8, 48),
        (20, 7, 32),
        (41, 13, 16),
    ] {
        let dims = [1, h, w, channels];
        let src = (0..h * w * channels)
            .map(|i| ((i * 379 + i / 9) & 255) as u8)
            .collect::<Vec<_>>();
        for (sx, sy) in [(1usize, 1usize), (2, 2), (1, 2)] {
            for input_zero in [0, 1, 127, 128, 173, 255] {
                let c = Depthwise {
                    stride: sy,
                    input_zero,
                    zero: 126,
                    weights: (0..9 * channels).map(|i| (i * 157 + 128) as u8).collect(),
                    bias: (0..channels).map(|i| i as i32 * 17 - 211).collect(),
                    scale: (0..channels).map(|i| (i + 1) as f32 / 8192.).collect(),
                };
                let mut expected = vec![0; h.div_ceil(sy) * w.div_ceil(sx) * channels];
                rows::<9>(&c, sx, &src, &dims, 0, &mut expected, portable);
                for block in [3, 7, 64] {
                    let mut actual = vec![0; expected.len()];
                    for (i, part) in actual.chunks_mut(block * channels).enumerate() {
                        depthwise(&c, sx, &src, &dims, i * block, part);
                    }
                    assert_eq!(
                        actual, expected,
                        "{dims:?}, {sx}x{sy} stride, offset {input_zero}, block {block}"
                    );
                }
            }
        }
    }
}

#[test]
fn rectangular_windows_and_vertical_downsampling_use_the_correct_coordinates() {
    let n = 19;
    let x: Vec<u8> = (0..5 * 4 * n).map(|i| (i / n + 1) as u8).collect();
    for (height, width, stride, tap, expected) in [
        (3, 3, 2, 5, vec![2, 3, 4, 0, 10, 11, 12, 0, 18, 19, 20, 0]),
        (
            1,
            7,
            1,
            5,
            vec![
                3, 4, 0, 0, 7, 8, 0, 0, 11, 12, 0, 0, 15, 16, 0, 0, 19, 20, 0, 0,
            ],
        ),
        (
            7,
            7,
            1,
            3,
            vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8],
        ),
    ] {
        let mut c = Depthwise {
            stride,
            input_zero: 0,
            zero: 0,
            weights: vec![0; n * height * width],
            bias: vec![0; n],
            scale: vec![1.; n],
        };
        c.weights[tap * n..(tap + 1) * n].fill(1);
        let mut out = vec![0; expected.len() * n];
        for (i, p) in out.chunks_mut(n * 3).enumerate() {
            depthwise(&c, 1, &x, &[1, 5, 4, n], i * 3, p);
        }
        for (row, value) in out.chunks(n).zip(expected) {
            assert_eq!(row, vec![value; n]);
        }
    }
}
