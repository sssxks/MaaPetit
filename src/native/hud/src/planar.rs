//! Convert 16 interleaved viewport pixels per load. A single pass
//! supplies all three model channels. Match the scalar rounding order.
use crate::shore::{AREA, OVERLAP, Tensor, VIEW_BYTES};
use std::arch::aarch64::*;

const STRIDE: usize = 1280 * 4;
const FISH: usize = 640 * 384;

#[target_feature(enable = "neon")]
pub(super) fn fish(rows: &[[u8; STRIDE]; 720], [red, green, blue]: &mut [[f32; FISH]; 3]) {
    for plane in [&mut *red, &mut *green, &mut *blue] {
        plane[..12 * 640].fill(114. / 255.);
        plane[372 * 640..].fill(114. / 255.);
    }
    // SAFETY: each row holds 80 blocks of 16 BGRA pixels. Each pair of
    // rows contributes 80 groups of 8 values to a non-padding output row.
    unsafe {
        let scale = vdupq_n_f32(1. / 255.);
        for (y, [a, b]) in rows.as_chunks::<2>().0.iter().enumerate() {
            for block in 0..80 {
                let top = vld4q_u8(a.as_ptr().add(block * 64));
                let bottom = vld4q_u8(b.as_ptr().add(block * 64));
                let store = |dst: &mut [f32; FISH], a, b| {
                    let sums = vpadalq_u8(vpaddlq_u8(a), b);
                    let mean = vrshrq_n_u16::<2>(sums);
                    let lo = vcvtq_f32_u32(vmovl_u16(vget_low_u16(mean)));
                    let hi = vcvtq_f32_u32(vmovl_high_u16(mean));
                    let p = dst.as_mut_ptr().add((y + 12) * 640 + block * 8);
                    vst1q_f32(p, vmulq_f32(lo, scale));
                    vst1q_f32(p.add(4), vmulq_f32(hi, scale));
                };
                store(blue, top.0, bottom.0);
                store(green, top.1, bottom.1);
                store(red, top.2, bottom.2);
            }
        }
    }
}

#[target_feature(enable = "neon")]
pub(super) fn fish_rgb(rows: &[[u8; STRIDE]; 720], image: &mut [u8; 360 * 640 * 3]) {
    // SAFETY: each pair of 16-pixel BGRA blocks produces exactly eight
    // RGB pixels. Only the unpadded 360 rows are passed to this function.
    unsafe {
        for ([a, b], line) in rows
            .as_chunks::<2>()
            .0
            .iter()
            .zip(image.as_chunks_mut::<{ 640 * 3 }>().0)
        {
            for (block, dst) in line.as_chunks_mut::<24>().0.iter_mut().enumerate() {
                let top = vld4q_u8(a.as_ptr().add(block * 64));
                let bottom = vld4q_u8(b.as_ptr().add(block * 64));
                let average = |a, b| vrshrn_n_u16::<2>(vpadalq_u8(vpaddlq_u8(a), b));
                vst3_u8(
                    dst.as_mut_ptr(),
                    uint8x8x3_t(
                        average(top.2, bottom.2),
                        average(top.1, bottom.1),
                        average(top.0, bottom.0),
                    ),
                );
            }
        }
    }
}

#[target_feature(enable = "neon")]
pub(super) fn shore(view: &[u8; VIEW_BYTES], [red, green, blue]: &mut Tensor) {
    let rows = view.as_chunks::<STRIDE>().0;
    // SAFETY: 16 BGRA pixels per load, four groups of four per store.
    // All 80 blocks are inside the 1280-pixel rows and 320-value planes.
    unsafe {
        let norm = vdupq_n_f32(255.);
        for y in 0..192 {
            let start = y * 15 / 4;
            for block in 0..80 {
                let zero = vdupq_n_f32(0.);
                let (mut b, mut g, mut r) = (zero, zero, zero);
                for (row, &quarters) in rows[start..].iter().zip(OVERLAP[y % 4]) {
                    let w = vdupq_n_f32(f32::from(quarters) / 60.);
                    let pixels = vld4q_u8(row.as_ptr().add(block * 64));
                    let add = |sum, channel| {
                        let groups = vpaddlq_u16(vpaddlq_u8(channel));
                        vaddq_f32(sum, vmulq_f32(vcvtq_f32_u32(groups), w))
                    };
                    b = add(b, pixels.0);
                    g = add(g, pixels.1);
                    r = add(r, pixels.2);
                }
                let store = |dst: &mut [f32; AREA], sum| {
                    let values = vdivq_f32(vrndnq_f32(sum), norm);
                    vst1q_f32(dst.as_mut_ptr().add(y * 320 + block * 4), values)
                };
                store(blue, b);
                store(green, g);
                store(red, r);
            }
        }
    }
}

#[test]
fn both_inputs_match_the_scalar_paths_including_halfway_cases() {
    let mut view = vec![0u8; VIEW_BYTES];
    let mut seed = 0x6253af8fu32;
    for p in &mut view {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        *p = seed as u8;
    }
    let mut expected = vec![0.; 3 * FISH];
    let mut actual = expected.clone();
    let pixels: &[u8; VIEW_BYTES] = view.as_slice().try_into().unwrap();
    crate::tensor::scalar_fish(
        pixels.as_chunks::<STRIDE>().0,
        expected.as_chunks_mut::<FISH>().0,
    );
    crate::fish_tensor(pixels, &mut actual).unwrap();
    assert!(actual == expected);
    let reference: &mut Tensor = expected[..3 * AREA]
        .as_chunks_mut::<AREA>()
        .0
        .try_into()
        .unwrap();
    let result: &mut Tensor = actual[..3 * AREA]
        .as_chunks_mut::<AREA>()
        .0
        .try_into()
        .unwrap();
    crate::shore::scalar_preprocess(pixels, reference);
    crate::preprocess_shore(pixels, result);
    assert!(result == reference);
}
