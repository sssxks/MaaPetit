//! Center 1024×576 of a mobile frame, scaled to the desktop 1280×720 view.
//! Match the two fixed-point passes of OpenCV INTER_LINEAR for byte pixels.
#[cfg(target_arch = "x86_64")]
mod x86;

const WIDTH: usize = 1280;
const HEIGHT: usize = 576;
const VIEW_HEIGHT: usize = 720;
const ONE: u32 = 2048;

fn taps(out: usize, limit: usize) -> (usize, usize, u32) {
    // Pixel centers map to (out + 0.5) * 4/5 - 0.5.
    let tenths = out as i32 * 8 - 1;
    let base = tenths.div_euclid(10);
    let right = (tenths.rem_euclid(10) as u32 * ONE + 5) / 10;
    (
        base.max(0) as usize,
        ((base + 1) as usize).min(limit - 1),
        right,
    )
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod neon;
#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
use neon as kernel;

#[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
use scalar as kernel;
#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
mod scalar {
    use super::{LINE, ONE, WIDTH, taps};
    type Row = [[u32; 3]; WIDTH];
    pub(super) const ZERO: Row = [[0; 3]; WIDTH];

    pub(super) fn horizontal(row: &[u8; LINE], dst: &mut Row) {
        let row = row.as_chunks::<4>().0;
        for (x, pixel) in dst.iter_mut().enumerate() {
            let (lo, hi, w) = taps(x, 1024);
            for (i, value) in pixel.iter_mut().enumerate() {
                *value = (u32::from(row[128 + lo][i]) * (ONE - w)
                    + u32::from(row[128 + hi][i]) * w)
                    >> 4;
            }
        }
    }

    pub(super) fn vertical(top: &Row, bottom: &Row, w: u32, row: &mut [u8; LINE]) {
        for ((pixel, a), b) in row.as_chunks_mut::<4>().0.iter_mut().zip(top).zip(bottom) {
            for i in 0..3 {
                let upper = (a[i] * (ONE - w)) >> 16;
                let lower = (b[i] * w) >> 16;
                pixel[i] = ((upper + lower + 2) >> 2) as u8;
            }
            pixel[3] = 255;
        }
    }
}

const LINE: usize = WIDTH * 4;

/// Input and output are tightly packed BGRA. Output alpha is opaque.
pub fn desktop_view(input: &[u8], output: &mut [u8]) -> Option<()> {
    if input.len() != LINE * HEIGHT || output.len() != LINE * VIEW_HEIGHT {
        return None;
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: both callbacks require AVX2, checked once for this frame.
        unsafe {
            resize(
                input,
                output,
                [0; LINE],
                |src, dst| x86::horizontal(src, dst),
                |a, b, w, row| x86::vertical(a, b, w, row),
            );
        }
        return Some(());
    }
    resize(
        input,
        output,
        kernel::ZERO,
        kernel::horizontal,
        kernel::vertical,
    );
    Some(())
}

fn resize<Row: Copy>(
    input: &[u8],
    output: &mut [u8],
    zero: Row,
    horizontal: impl Fn(&[u8; LINE], &mut Row),
    vertical: impl Fn(&Row, &Row, u32, &mut [u8; LINE]),
) {
    let src = input.as_chunks::<LINE>().0;
    let mut rows = [zero; 2];
    let mut next = 0;
    for (i, dst) in output.as_chunks_mut::<LINE>().0.iter_mut().enumerate() {
        let (a, b, w) = taps(i, HEIGHT);
        while next <= b {
            horizontal(&src[next], &mut rows[next % 2]);
            next += 1;
        }
        vertical(&rows[a % 2], &rows[b % 2], w, dst);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(
        target_arch = "x86_64",
        all(target_arch = "aarch64", target_feature = "neon")
    ))]
    #[test]
    fn packed_interpolation_reproduces_every_scalar_channel() {
        let mut input = vec![0u8; LINE * HEIGHT];
        let mut seed = 0x6bc61927u32;
        for byte in &mut input {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *byte = seed as u8;
        }
        let mut expected = vec![0; LINE * VIEW_HEIGHT];
        resize(
            &input,
            &mut expected,
            scalar::ZERO,
            scalar::horizontal,
            scalar::vertical,
        );
        let mut output = vec![0; expected.len()];
        desktop_view(&input, &mut output).unwrap();
        assert!(output == expected);
    }

    #[test]
    fn crop_before_scaling_and_replicate_edges() {
        let mut input = vec![0; WIDTH * HEIGHT * 4];
        input[128 * 4..129 * 4].copy_from_slice(&[100, 50, 200, 0]);
        let last = (WIDTH * HEIGHT - 129) * 4;
        input[last..last + 4].copy_from_slice(&[10, 20, 30, 0]);
        let mut output = vec![0; WIDTH * VIEW_HEIGHT * 4];
        desktop_view(&input, &mut output).unwrap();
        assert_eq!(&output[..8], &[100, 50, 200, 255, 30, 15, 60, 255]);
        assert_eq!(output.last_chunk::<4>(), Some(&[10, 20, 30, 255]));
    }
}
