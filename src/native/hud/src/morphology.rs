//! Grayscale opening with elliptical structuring elements. The outside-most
//! row has radius zero. Extend each horizontal span once and reuse it on
//! both halves of the footprint.

#[inline]
fn combine<const ERODE: bool>(dst: &mut [u8], src: &[u8]) {
    for (a, &b) in dst.iter_mut().zip(src) {
        *a = if ERODE { (*a).min(b) } else { (*a).max(b) };
    }
}

#[inline]
pub(super) fn ellipse<const ERODE: bool>(
    src: &[u8],
    dst: &mut [u8],
    row: &mut [u8],
    radii: &[usize],
) {
    let w = row.len();
    let h = src.len() / w;
    dst.fill(if ERODE { 255 } else { 0 });
    for (y, line) in src.chunks_exact(w).enumerate() {
        row.copy_from_slice(line);
        let mut span = 0;
        for (dy, &r) in radii.iter().enumerate().rev() {
            while span < r && span + 1 < w {
                span += 1;
                combine::<ERODE>(&mut row[span..], &line[..w - span]);
                combine::<ERODE>(&mut row[..w - span], &line[span..]);
            }
            if y + dy < h {
                combine::<ERODE>(&mut dst[(y + dy) * w..][..w], row);
            }
            if dy != 0 && y >= dy {
                combine::<ERODE>(&mut dst[(y - dy) * w..][..w], row);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipped_row_extrema_agree_with_the_reference_footprint() {
        for width in [3, 33] {
            let pixels: Vec<_> = (0..width * 23)
                .map(|i| ((i * 31 + i / 7) % 255) as u8)
                .collect();
            for radii in [&[4, 4, 3, 3, 0][..], &[7, 7, 7, 6, 6, 5, 4, 0]] {
                let mut lo = vec![0; pixels.len()];
                let mut hi = lo.clone();
                let mut span = vec![0; width];
                ellipse::<true>(&pixels, &mut lo, &mut span, radii);
                ellipse::<false>(&pixels, &mut hi, &mut span, radii);
                for i in 0..pixels.len() {
                    let (x, y) = (i % width, i / width);
                    let neighbors = pixels.iter().enumerate().filter_map(|(j, &v)| {
                        let r = radii.get(y.abs_diff(j / width))?;
                        (x.abs_diff(j % width) <= *r).then_some(v)
                    });
                    assert_eq!(
                        (lo[i], hi[i]),
                        (neighbors.clone().min().unwrap(), neighbors.max().unwrap())
                    );
                }
            }
        }
    }
}
