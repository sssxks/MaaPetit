/// OpenCV represents hue in half degrees and uses 12 fractional bits in its
/// 8-bit conversion tables.
#[inline]
pub fn bgr_to_hsv(pixel: [u8; 3]) -> [u8; 3] {
    let [b, g, r] = pixel.map(i32::from);
    let v = r.max(g).max(b);
    let d = v - r.min(g).min(b);
    if d == 0 {
        return [0, 0, v as u8];
    }
    let h = if v == r {
        g - b
    } else if v == g {
        b - r + 2 * d
    } else {
        r - g + 4 * d
    };
    let hue = (h * ((30 * 4096 + d / 2) / d) + 2048) >> 12;
    let saturation = (d * ((255 * 4096 + v / 2) / v) + 2048) >> 12;
    [hue.rem_euclid(180) as u8, saturation as u8, v as u8]
}
