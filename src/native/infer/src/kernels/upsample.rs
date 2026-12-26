//! Twofold half-pixel interpolation in an unchanged affine quantization.
//! The nearest source carries weight 9/16. The other three carry 3, 3, 1.
fn pair(i: usize, n: usize) -> (usize, usize) {
    let near = i / 2;
    let far = if i.is_multiple_of(2) {
        near.saturating_sub(1)
    } else {
        (near + 1).min(n - 1)
    };
    (near, far)
}

pub(crate) fn upsample(src: &[u8], dims: &[usize], start: usize, dst: &mut [u8]) {
    let (h, w, c) = (dims[1], dims[2], dims[3]);
    for (i, pixel) in dst.chunks_exact_mut(c).enumerate() {
        let (r, s) = pair((i + start) / (2 * w), h);
        let (x, y) = pair((i + start) % (2 * w), w);
        let at = |row: usize, col: usize| {
            let base = (row * w + col) * c;
            &src[base..base + c]
        };
        let (a, b, d, e) = (at(r, x), at(r, y), at(s, x), at(s, y));
        for j in 0..c {
            let sum =
                9 * u16::from(a[j]) + 3 * (u16::from(b[j]) + u16::from(d[j])) + u16::from(e[j]);
            // Divide by 16 with ties to even.
            pixel[j] = ((sum + 7 + ((sum >> 4) & 1)) >> 4) as u8;
        }
    }
}

#[test]
fn half_pixel_edges_and_ties_match_float_interpolation() {
    let x = [12, 14, 18, 0, 255, 188];
    let mut out = [0u8; 24];
    for (i, dst) in out.chunks_mut(5).enumerate() {
        upsample(&x, &[1, 2, 3, 1], i * 5, dst);
    }
    let mut f = [0f32; 24];
    super::resize(&x.map(f32::from), &[1, 1, 2, 3], 4, 6, false, 0, &mut f);
    assert_eq!(out, f.map(|v| v.round_ties_even() as u8))
}
