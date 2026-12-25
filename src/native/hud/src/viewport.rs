//! Center 1024×576 of a mobile frame, scaled to the desktop 1280×720 view.
//! Match the two fixed-point passes of OpenCV INTER_LINEAR for byte pixels.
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

fn horizontal(row: &[[u8; 4]], dst: &mut [[u32; 3]]) {
    for (x, pixel) in dst.iter_mut().enumerate() {
        let (lo, hi, w) = taps(x, 1024);
        for (i, value) in pixel.iter_mut().enumerate() {
            *value =
                (u32::from(row[128 + lo][i]) * (ONE - w) + u32::from(row[128 + hi][i]) * w) >> 4;
        }
    }
}

/// Input and output are tightly packed BGRA. Output alpha is opaque.
pub fn desktop_view(input: &[u8], output: &mut [u8]) -> Option<()> {
    if input.len() != WIDTH * HEIGHT * 4 || output.len() != WIDTH * VIEW_HEIGHT * 4 {
        return None;
    }
    let (src, _) = input.as_chunks::<4>();
    let mut rows = [[[0u32; 3]; WIDTH]; 2];
    let mut next = 0;
    for (y, row) in output
        .as_chunks_mut::<{ WIDTH * 4 }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let (top, bottom, w) = taps(y, HEIGHT);
        while next <= bottom {
            horizontal(&src[next * WIDTH..][..WIDTH], &mut rows[next % 2]);
            next += 1;
        }
        for ((pixel, a), b) in row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&rows[top % 2])
            .zip(&rows[bottom % 2])
        {
            for i in 0..3 {
                let upper = (a[i] * (ONE - w)) >> 16;
                let lower = (b[i] * w) >> 16;
                pixel[i] = ((upper + lower + 2) >> 2) as u8;
            }
            pixel[3] = 255;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
