//! Circular gift markers have different corner backgrounds on cards, tabs and the desk.
//! Match their interior in BGR using a separate mean per channel.
use super::super::template::hsv;
use super::{Point, Roi, Screen};
use image::{
    imageops::{resize, FilterType},
    RgbImage,
};
use std::sync::LazyLock;

const STRIDE: usize = 1280;
static ICON: LazyLock<RgbImage> = LazyLock::new(|| {
    image::load_from_memory(include_bytes!(
        "../../../../../../../resource/image/ui/gift_badge.png"
    ))
    .expect("embedded reward icon")
    .into_rgb8()
});
static SMALL: LazyLock<[Mask; 4]> = LazyLock::new(|| [17, 18, 20, 22].map(Mask::new));
static LARGE: LazyLock<[Mask; 4]> = LazyLock::new(|| [35, 38, 41, 44].map(Mask::new));

struct Mask {
    side: usize,
    samples: Vec<(usize, [i32; 3])>,
    energy: f64,
}

impl Mask {
    fn new(side: usize) -> Self {
        let image = resize(&*ICON, side as u32, side as u32, FilterType::Triangle);
        let mid = (side as f64 - 1.) * 0.5;
        let mut samples = Vec::new();
        let mut sums = [0i32; 3];
        let mut squares = 0;
        for (x, y, pixel) in image.enumerate_pixels() {
            if (x as f64 - mid).hypot(y as f64 - mid) > 0.44 * side as f64 {
                continue;
            }
            let [r, g, b] = pixel.0.map(i32::from);
            for (sum, v) in sums.iter_mut().zip([b, g, r]) {
                *sum += v;
                squares += v * v;
            }
            samples.push((y as usize * STRIDE + x as usize, [b, g, r]));
        }
        let n = samples.len() as i32;
        for (_, channels) in &mut samples {
            for (v, mean) in channels.iter_mut().zip(sums) {
                *v = *v * n - mean;
            }
        }
        Self {
            side,
            samples,
            energy: variance(squares, sums, n),
        }
    }

    fn score(&self, patch: &[[u8; 3]]) -> f64 {
        let mut sums = [0i32; 3];
        let mut squares = 0;
        let mut cross = 0i64;
        let mut orange = 0;
        let mut white = 0;
        for &(index, expected) in &self.samples {
            let actual = patch[index].map(i32::from);
            let [b, g, r] = actual;
            let [h, s, v] = hsv(r, g, b);
            orange += i32::from((2..=20).contains(&h) && s >= 100 && v >= 145);
            white += i32::from(s <= 120 && v >= 165);
            for c in 0..3 {
                sums[c] += actual[c];
                squares += actual[c] * actual[c];
                cross += i64::from(expected[c]) * i64::from(actual[c]);
            }
        }
        let n = self.samples.len() as i32;
        if orange * 100 < 18 * n || white * 10 < n {
            return 0.;
        }
        let energy = variance(squares, sums, n);
        if energy <= 0. {
            return 0.;
        }
        cross as f64 / (self.energy * energy).sqrt()
    }
}

fn variance(squares: i32, sums: [i32; 3], n: i32) -> f64 {
    f64::from(squares) * f64::from(n) - sums.into_iter().map(|s| f64::from(s).powi(2)).sum::<f64>()
}

pub(super) fn badges(screen: &impl Screen, roi: Roi, threshold: f64) -> Vec<Point> {
    scan(screen, roi, &*SMALL, threshold)
}

pub(super) fn chests(screen: &impl Screen, roi: Roi) -> Vec<Point> {
    scan(screen, roi, &*LARGE, 0.72)
}

fn scan(screen: &impl Screen, [x, y, w, h]: Roi, masks: &[Mask], threshold: f64) -> Vec<Point> {
    let pixels = screen.pixels().as_chunks::<3>().0;
    if pixels.len() != STRIDE * 720 {
        return vec![];
    }
    let left = x.max(0) as usize;
    let top = y.max(0) as usize;
    let right = (x + w).clamp(0, 1280) as usize;
    let bottom = (y + h).clamp(0, 720) as usize;
    let mut hits = Vec::<(Point, f64)>::new();
    // Look for an orange left rim, a white bow and a second orange rim
    // before comparing all pixels. Most of the page fails the first check.
    for cy in top..bottom {
        for anchor in left..right {
            let [b, g, r] = pixels[cy * STRIDE + anchor];
            if r < 145 || r.saturating_sub(b) < 50 || g <= b {
                continue;
            }
            for mask in masks {
                let half = mask.side / 2;
                let rim = mask.side / 6;
                if anchor < left + rim || cy < top + half {
                    continue;
                }
                let x = anchor - rim;
                let y = cy - half;
                if x + mask.side > right || y + mask.side > bottom {
                    continue;
                }
                let [b, _, r] = pixels[cy * STRIDE + x + mask.side - rim - 1];
                if r.saturating_sub(b) < 45 {
                    continue;
                }
                let [b, _, r] = pixels[(cy - rim) * STRIDE + x + half];
                if r < 155 || r.saturating_sub(b) > 120 {
                    continue;
                }
                let score = mask.score(&pixels[y * STRIDE + x..]);
                if score < threshold {
                    continue;
                }
                let center = ((x + half) as i32, cy as i32);
                if let Some(hit) = hits.iter_mut().find(|((hx, hy), _)| {
                    (center.0 - *hx).abs() <= 16 && (center.1 - *hy).abs() <= 16
                }) {
                    if score > hit.1 {
                        *hit = (center, score);
                    }
                } else {
                    hits.push((center, score));
                }
            }
        }
    }
    hits.sort_unstable_by_key(|&((x, y), _)| (y, x));
    hits.into_iter().map(|(pt, _)| pt).collect()
}

#[cfg(test)]
pub(super) fn paste(pixels: &mut [u8], (x, y): Point, side: u32) {
    let icon = resize(&*ICON, side, side, FilterType::Triangle);
    for (dx, dy, pixel) in icon.enumerate_pixels() {
        let [r, g, b] = pixel.0;
        let i = ((y as usize + dy as usize) * STRIDE + x as usize + dx as usize) * 3;
        pixels[i..i + 3].copy_from_slice(&[b, g, r]);
    }
}
