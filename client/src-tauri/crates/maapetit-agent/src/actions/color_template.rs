use std::path::Path;
pub(super) type Pixels = [[u8; 3]];
const WIDTH: usize = 1280;
pub(super) struct Template {
    width: usize,
    height: usize,
    points: Vec<(usize, [i32; 3])>,
    sum: [i64; 3],
    power: i64,
}

impl Template {
    pub(super) fn load(path: &Path) -> Option<Self> {
        Self::from_image(&image::open(path).ok()?.into_rgba8())
    }

    pub(super) fn from_image(image: &image::RgbaImage) -> Option<Self> {
        let (width, height) = image.dimensions();
        if width > 128 || height > 128 {
            return None;
        }
        let mut points = Vec::new();
        let mut sum = [0; 3];
        let mut power = 0;
        for (x, y, pixel) in image.enumerate_pixels() {
            let [r, g, b, a] = pixel.0;
            if a == 0 {
                continue;
            }
            let rgb = [b, g, r].map(i32::from);
            for i in 0..3 {
                sum[i] += i64::from(rgb[i]);
                power += i64::from(rgb[i] * rgb[i]);
            }
            points.push((y as usize * WIDTH + x as usize, rgb));
        }
        (power > 0).then_some(Self {
            width: width as usize,
            height: height as usize,
            points,
            sum,
            power,
        })
    }

    // Normalized squared difference and per-channel centered correlation
    // over the same opaque pixels. Accumulate their shared dot product once.
    pub(super) fn found(
        &self,
        pixels: &Pixels,
        [x, y, w, h]: [usize; 4],
        sq: f64,
        cc: f64,
    ) -> bool {
        self.search(pixels, [x, y, w, h], Some(sq), cc, false)
            .is_some()
    }
    pub(super) fn center(
        &self,
        pixels: &Pixels,
        roi: [usize; 4],
        sq: f64,
        cc: f64,
    ) -> Option<(i32, i32)> {
        self.search(pixels, roi, Some(sq), cc, true)
    }
    pub(super) fn correlates(&self, pixels: &Pixels, roi: [usize; 4], cc: f64) -> bool {
        self.search(pixels, roi, None, cc, false).is_some()
    }

    fn search(
        &self,
        pixels: &Pixels,
        [x, y, w, h]: [usize; 4],
        sq: Option<f64>,
        cc: f64,
        locate: bool,
    ) -> Option<(i32, i32)> {
        if self.width > w
            || self.height > h
            || pixels.len() != 1280 * 720
            || x.checked_add(w)? > 1280
            || y.checked_add(h)? > 720
        {
            return None;
        }
        let mut best = None;
        let mut best_score = cc * cc;
        let n = self.points.len() as i64;
        let dot = |a: [i64; 3], b: [i64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let norm = n * self.power - dot(self.sum, self.sum);
        let (mut sq_ok, mut cc_ok) = (false, false);
        for top in y..=y + h - self.height {
            for left in x..=x + w - self.width {
                let base = top * WIDTH + left;
                let mut sum = [0i32; 3];
                let (mut power, mut product) = (0i64, 0i64);
                for &(offset, reference) in &self.points {
                    let p = pixels[base + offset].map(i32::from);
                    for i in 0..3 {
                        sum[i] += p[i];
                        power += i64::from(p[i] * p[i]);
                        product += i64::from(reference[i] * p[i]);
                    }
                }
                if power == 0 {
                    continue;
                }
                let distance = (power + self.power - 2 * product) as f64;
                let good_color = sq.is_none_or(|sq| {
                    distance <= (1. - sq) * (power as f64 * self.power as f64).sqrt()
                });
                sq_ok |= good_color;
                let sum = sum.map(i64::from);
                let centered = n * product - dot(sum, self.sum);
                let variance = n * power - dot(sum, sum);
                let score = if centered > 0 && variance > 0 && norm > 0 {
                    (centered as f64).powi(2) / (norm as f64 * variance as f64)
                } else {
                    0.
                };
                let center = (
                    (left + self.width / 2) as i32,
                    (top + self.height / 2) as i32,
                );
                cc_ok |= score >= cc * cc;
                if !locate && sq_ok && cc_ok {
                    return Some(center);
                }
                if locate && good_color && score >= best_score {
                    best_score = score;
                    best = Some(center);
                }
            }
        }
        best
    }
}
