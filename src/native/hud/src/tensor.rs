//! RGB inputs for fish_det and reticle_cls from a 1280×720 BGRA view.
const W: usize = 1280;
const H: usize = 720;
const SCALE: f32 = 1. / 255.;

pub fn fish(frame: &[u8], output: &mut [f32]) -> Option<()> {
    if frame.len() != W * H * 4 || output.len() != 3 * 640 * 384 {
        return None;
    }
    let (rows, _) = frame.as_chunks::<{ W * 4 }>();
    let (planes, _) = output.as_chunks_mut::<{ 640 * 384 }>();
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: checked NEON support and both frame sizes above.
        unsafe {
            crate::planar::fish(rows.try_into().ok()?, planes.try_into().ok()?);
        }
        return Some(());
    }
    scalar_fish(rows, planes);
    Some(())
}

/// Produce the same 2x2 box average and letterbox as the planar model,
/// directly in a quantized NHWC input. The calibrated unit is 1/255.
pub fn fish_rgb(frame: &[u8], output: &mut [u8]) -> Option<()> {
    if frame.len() != W * H * 4 || output.len() != 640 * 384 * 3 {
        return None;
    }
    let rows = frame.as_chunks::<{ W * 4 }>().0;
    let (top, rest) = output.split_at_mut(12 * 640 * 3);
    let (image, bottom) = rest.split_at_mut(360 * 640 * 3);
    top.fill(114);
    bottom.fill(114);
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: checked NEON support and both frame sizes above.
        unsafe {
            crate::planar::fish_rgb(rows.try_into().ok()?, image.try_into().ok()?);
        }
        return Some(());
    }
    for ([a, b], line) in rows
        .as_chunks::<2>()
        .0
        .iter()
        .zip(image.as_chunks_mut::<{ 640 * 3 }>().0)
    {
        for (x, pixel) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *pixel = [2, 1, 0].map(|c| average(a, b, x * 8 + c));
        }
    }
    Some(())
}

fn average(a: &[u8; W * 4], b: &[u8; W * 4], i: usize) -> u8 {
    let sum = u16::from(a[i]) + u16::from(a[i + 4]) + u16::from(b[i]) + u16::from(b[i + 4]);
    ((sum + 2) / 4) as u8
}

pub(super) fn scalar_fish(rows: &[[u8; W * 4]], planes: &mut [[f32; 640 * 384]]) {
    for (channel, plane) in planes.iter_mut().rev().enumerate() {
        let (pad, rest) = plane.split_at_mut(12 * 640);
        let (image, bottom) = rest.split_at_mut(360 * 640);
        pad.fill(114. / 255.);
        bottom.fill(114. / 255.);
        for (y, line) in image.as_chunks_mut::<640>().0.iter_mut().enumerate() {
            let a = &rows[2 * y];
            let b = &rows[2 * y + 1];
            for (x, dest) in line.iter_mut().enumerate() {
                let i = x * 8 + channel;
                *dest = f32::from(average(a, b, i)) * SCALE;
            }
        }
    }
}

/// Use a 192×144 source window centered on the float. Each pair of
/// destination rows covers three input rows, with weights 2:1 then 1:2.
pub fn bobber(frame: &[u8], [cx, cy]: [i32; 2], output: &mut [f32]) -> Option<()> {
    if frame.len() != W * H * 4
        || output.len() != 3 * 96 * 96
        || !(0..W as i32).contains(&cx)
        || !(0..H as i32).contains(&cy)
    {
        return None;
    }
    let (pixels, _) = frame.as_chunks::<4>();
    let (planes, _) = output.as_chunks_mut::<{ 96 * 96 }>();
    for (channel, plane) in planes.iter_mut().rev().enumerate() {
        for (y, line) in plane.as_chunks_mut::<96>().0.iter_mut().enumerate() {
            let row = cy - 72 + y as i32 * 3 / 2;
            let top = row.clamp(0, H as i32 - 1) as usize * W;
            let bottom = (row + 1).clamp(0, H as i32 - 1) as usize * W;
            let weight = if y.is_multiple_of(2) { 2 } else { 1 };
            for (x, dest) in line.iter_mut().enumerate() {
                let col = cx - 96 + x as i32 * 2;
                let left = col.clamp(0, W as i32 - 1) as usize;
                let right = (col + 1).clamp(0, W as i32 - 1) as usize;
                let pair = |start: usize| {
                    u16::from(pixels[start + left][channel])
                        + u16::from(pixels[start + right][channel])
                };
                let total = weight * pair(top) + (3 - weight) * pair(bottom);
                *dest = (f32::from(total) / 6.).round_ties_even() * SCALE;
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_bytes_match_planar_quantization_including_padding_and_rounding() {
        let frame = (0..W * H * 4)
            .map(|i| i.wrapping_mul(0x9e3779b9).rotate_right(17) as u8)
            .collect::<Vec<_>>();
        let mut input = vec![0.; 640 * 384 * 3];
        let mut packed = vec![0; input.len()];
        scalar_fish(
            frame.as_chunks::<{ W * 4 }>().0,
            input.as_chunks_mut::<{ 640 * 384 }>().0,
        );
        fish_rgb(&frame, &mut packed).unwrap();
        for (i, pixel) in packed.as_chunks::<3>().0.iter().enumerate() {
            assert_eq!(
                *pixel,
                [0, 1, 2].map(|c| (input[c * 640 * 384 + i] / SCALE).round_ties_even() as u8)
            );
        }
    }

    #[test]
    fn letterbox_and_edge_replication_keep_rgb_order() {
        let mut frame = vec![0; W * H * 4];
        frame[..4].copy_from_slice(&[20, 40, 80, 255]);
        let mut input = vec![0.; 640 * 384 * 3];
        fish(&frame, &mut input).unwrap();
        assert_eq!(input[0], 114. / 255.);
        assert_eq!(input[12 * 640], 20. * SCALE);
        assert_eq!(input[2 * 640 * 384 + 12 * 640], 5. * SCALE);
        let patch = &mut input[..96 * 96 * 3];
        bobber(&frame, [0, 0], patch).unwrap();
        assert_eq!(patch[0], 80. * SCALE);
        assert_eq!(patch[96 * 96], 40. * SCALE);
        assert_eq!(patch[2 * 96 * 96], 20. * SCALE);
    }
}
