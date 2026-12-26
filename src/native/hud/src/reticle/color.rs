//! Compute the white, red and ring response planes from 16 BGRA pixels.
use super::{Detector, H, HALF, W};
use std::arch::aarch64::*;

#[target_feature(enable = "neon")]
pub(super) fn extract(d: &mut Detector, pixels: &[[u8; 4]]) {
    assert_eq!(pixels.len(), W * H);
    assert_eq!(d.ring.len(), W * H);
    assert_eq!(d.scratch.len(), W * H);
    assert_eq!(d.red.len(), W * H);
    assert_eq!(d.small.len(), HALF * (H / 2));
    // SAFETY: each 1280-pixel row is divisible by 16. All stores stay in
    // the corresponding full or half row. Boolean lanes are exactly 0/1.
    unsafe {
        for (y, row) in pixels.as_chunks::<W>().0.iter().enumerate() {
            let start = y * W;
            for (k, chunk) in row.as_chunks::<16>().0.iter().enumerate() {
                let i = start + k * 16;
                let pix = vld4q_u8(chunk.as_ptr().cast());
                let (b, g, r) = (pix.0, pix.1, pix.2);
                let v = vmaxq_u8(r, vmaxq_u8(g, b));
                let delta = vsubq_u8(v, vminq_u8(r, vminq_u8(g, b)));
                let gb = vabdq_u8(g, b);
                let grey = vdupq_n_f32(0.);
                let small = d.small.as_mut_ptr().add(y / 2 * HALF + k * 8);
                let mut half = |value: uint8x8_t, diff: uint8x8_t, hue: uint8x8_t, offset| {
                    // All integers are exact in f32. Non-integral quotients
                    // are at least 1/255 from an integer before truncation.
                    let den = vmovl_u8(value);
                    let num = vaddq_u16(vmull_u8(diff, vdup_n_u8(255)), vshrq_n_u16::<1>(den));
                    let mut lane = |a, b, j| {
                        let val = vcvtq_f32_u32(b);
                        let sat = vcvtq_u32_f32(vdivq_f32(
                            vcvtq_f32_u32(a),
                            vmaxq_f32(val, vdupq_n_f32(1.)),
                        ));
                        let s = vcvtq_f32_u32(sat);
                        let ring = vmaxq_f32(grey, vsubq_f32(val, vmulq_n_f32(s, 0.35)));
                        let white = vmaxq_f32(grey, vsubq_f32(val, vmulq_n_f32(s, 0.45)));
                        vst1q_f32(d.ring.as_mut_ptr().add(j), ring);
                        vst1q_u32(
                            d.scratch.as_mut_ptr().add(j),
                            vcvtaq_u32_f32(vmulq_n_f32(white, 100.)),
                        );
                        (vmovn_u32(sat), vmulq_n_f32(white, 0.25))
                    };
                    let (lo, a) = lane(
                        vmovl_u16(vget_low_u16(num)),
                        vmovl_u16(vget_low_u16(den)),
                        i + offset,
                    );
                    let (hi, b) = lane(vmovl_high_u16(num), vmovl_high_u16(den), i + offset + 4);
                    let dst = small.add(offset / 2);
                    let means = if y % 2 == 0 {
                        vpaddq_f32(a, b)
                    } else {
                        // Preserve the reference's row-major sum, including rounding.
                        vaddq_f32(
                            vaddq_f32(vld1q_f32(dst), vuzp1q_f32(a, b)),
                            vuzp2q_f32(a, b),
                        )
                    };
                    vst1q_f32(dst, means);
                    let saturated = vcgeq_u16(vcombine_u16(lo, hi), vdupq_n_u16(120));
                    let red =
                        vcleq_u16(vmull_u8(hue, vdup_n_u8(60)), vmull_u8(diff, vdup_n_u8(17)));
                    vmovn_u16(vandq_u16(saturated, red))
                };
                let lo = half(vget_low_u8(v), vget_low_u8(delta), vget_low_u8(gb), 0);
                let hi = half(vget_high_u8(v), vget_high_u8(delta), vget_high_u8(gb), 8);
                let high = vandq_u8(vceqq_u8(v, r), vcgeq_u8(v, vdupq_n_u8(150)));
                let red = vshrq_n_u8::<7>(vandq_u8(high, vcombine_u8(lo, hi)));
                vst1q_u8(d.red.as_mut_ptr().add(i).cast(), red);
            }
            let line = &mut d.red[start..start + W];
            if y < 90 {
                line.fill(false);
            }
            if y >= 633 {
                line[..192].fill(false);
            }
            if y >= 515 {
                line[1150..].fill(false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_rgb_values_match_the_scalar_planes_including_rounding() {
        if !std::arch::is_aarch64_feature_detected!("neon") {
            return;
        }
        let mut scalar = Detector::new(&[0; 1080], &[0; 1080]).unwrap();
        let mut arm = Detector::new(&[0; 1080], &[0; 1080]).unwrap();
        let mut data = vec![[0; 4]; W * H];
        for base in (0..1 << 24).step_by(data.len()) {
            for (i, p) in data.iter_mut().enumerate() {
                // An odd multiplier permutes 24-bit RGB and varies neighbors.
                *p = ((base + i) as u32).wrapping_mul(0x0060_9d3d).to_le_bytes();
            }
            scalar.extract(&data);
            // SAFETY: the running CPU supports Advanced SIMD.
            unsafe { extract(&mut arm, &data) };
            assert!(scalar.ring == arm.ring, "ring at {base}");
            assert!(scalar.scratch == arm.scratch, "white at {base}");
            assert!(scalar.red == arm.red, "red at {base}");
            assert!(scalar.small == arm.small, "downsampling at {base}");
        }
    }
}
