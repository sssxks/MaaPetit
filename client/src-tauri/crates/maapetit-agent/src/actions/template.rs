use std::path::Path;

use image::RgbaImage;
use maa_framework::{common::Rect, custom::RecognitionArgs};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

#[derive(Deserialize)]
struct Params {
    template: OneOrMany<String>,
    threshold: Option<OneOrMany<f64>>,
    roi: Option<[usize; 4]>,
    gray_limit: Option<[u8; 2]>,
    color: Option<[[u8; 3]; 2]>,
    #[serde(default)]
    mask: bool,
    scale_x: Option<f64>,
}

#[derive(Serialize)]
struct Detail<'a> {
    score: f64,
    template: &'a str,
    method: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<[[u8; 3]; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gray_limit: Option<[u8; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mask: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scale_x: Option<f64>,
}

#[derive(Clone, Copy)]
enum Filter {
    Gray(u8),
    Color([[u8; 3]; 2]),
}

impl Filter {
    fn accepts(self, [r, g, b]: [u8; 3]) -> bool {
        match self {
            Self::Gray(threshold) => {
                let y = 9798 * r as u32 + 19235 * g as u32 + 3735 * b as u32;
                ((y + 16384) >> 15) > threshold as u32
            }
            Self::Color([low, high]) => {
                let hsv = hsv(r as i32, g as i32, b as i32);
                (0..3).all(|i| (low[i]..=high[i]).contains(&hsv[i]))
            }
        }
    }
}

// OpenCV represents hue in half degrees and uses 12 fractional bits in its
// 8-bit conversion tables.
pub(super) fn hsv(r: i32, g: i32, b: i32) -> [u8; 3] {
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

pub(super) fn recognize(args: &RecognitionArgs<'_>) -> Option<(Rect, String)> {
    let params: Params = serde_json::from_str(args.param).ok()?;
    let image = args.image;
    let (w, h, channels) = (
        image.width() as usize,
        image.height() as usize,
        image.channels() as usize,
    );
    if !matches!(channels, 3 | 4) {
        return None;
    }
    let bytes = image.raw_data()?;
    let [x, y, width, height] = params.roi.unwrap_or([0, 0, w, h]);
    if width == 0 || height == 0 || x.checked_add(width)? > w || y.checked_add(height)? > h {
        return None;
    }
    let [lo, hi] = params.gray_limit.unwrap_or([210, 255]);
    if lo >= hi {
        return None;
    }
    let filter = match params.color {
        Some([low, high]) if high[0] <= 180 && (0..3).all(|i| low[i] <= high[i]) => {
            Filter::Color([low, high])
        }
        Some(_) => return None,
        None => Filter::Gray(lo),
    };
    let scale = params.scale_x.unwrap_or(1.0);
    if !(0.2..=5.0).contains(&scale) {
        return None;
    }
    let names = match params.template {
        OneOrMany::One(name) => vec![name],
        OneOrMany::Many(names) => names,
    };
    let thresholds = match params.threshold.unwrap_or(OneOrMany::One(0.8)) {
        OneOrMany::One(t) => vec![t; names.len()],
        OneOrMany::Many(ts) if ts.len() == names.len() => ts,
        _ => return None,
    };
    let root = Path::new("resource/image").canonicalize().ok()?;
    let frame = Binary::new(width, height, |dx, dy| {
        let p = ((y + dy) * w + x + dx) * channels;
        filter.accepts([bytes[p + 2], bytes[p + 1], bytes[p]])
    });
    for (name, threshold) in names.iter().zip(thresholds) {
        if !(0.0..=1.0).contains(&threshold) {
            return None;
        }
        let path = root.join(name).canonicalize().ok()?;
        if !path.starts_with(&root) {
            return None;
        }
        let image = image::open(path).ok()?.into_rgba8();
        let glyph = Glyph::new(&image, scale, params.mask, filter)?;
        let Some((dx, dy, score)) = glyph.best(&frame) else {
            continue;
        };
        if score >= threshold {
            let rect = Rect {
                x: (x + dx) as i32,
                y: (y + dy) as i32,
                width: glyph.width as i32,
                height: glyph.height as i32,
            };
            let detail = Detail {
                score,
                template: name,
                method: 3,
                color: params.color,
                gray_limit: params.color.is_none().then_some([lo, hi]),
                mask: params.mask.then_some("alpha"),
                scale_x: ((scale - 1.0).abs() > 1e-6).then_some(scale),
            };
            return Some((rect, serde_json::to_string(&detail).ok()?));
        }
    }
    None
}

// One zero word pads each row, so every bit offset can load two words
// without reading the next row.
pub(super) struct Binary {
    width: usize,
    height: usize,
    stride: usize,
    words: Vec<u64>,
}

impl Binary {
    pub(super) fn new(
        width: usize,
        height: usize,
        mut pixel: impl FnMut(usize, usize) -> bool,
    ) -> Self {
        let stride = width.div_ceil(64) + 1;
        let mut words = vec![0; height * stride];
        for y in 0..height {
            for x in 0..width {
                if pixel(x, y) {
                    words[y * stride + x / 64] |= 1 << (x % 64);
                }
            }
        }
        Self {
            width,
            height,
            stride,
            words,
        }
    }

    /// Threshold a zero-mean normalized correlation, including dark background pixels.
    pub(super) fn contains(&self, needle: &Self, threshold: f64) -> bool {
        self.find(needle, threshold, |_, _| true).is_some()
    }

    /// Select a matching center in a non-rectangular search area.
    pub(super) fn find(
        &self,
        needle: &Self,
        threshold: f64,
        mut inside: impl FnMut(usize, usize) -> bool,
    ) -> Option<(usize, usize)> {
        if needle.width > self.width || needle.height > self.height {
            return None;
        }
        let area = (needle.width * needle.height) as f64;
        let on = needle.words.iter().map(|w| w.count_ones()).sum::<u32>() as f64;
        let norm = on * (area - on);
        if norm == 0.0 {
            return None;
        }
        for y in 0..=self.height - needle.height {
            for x in 0..=self.width - needle.width {
                let center = (x + needle.width / 2, y + needle.height / 2);
                if !inside(center.0, center.1) {
                    continue;
                }
                let (mut shared, mut total) = (0, 0);
                for dy in 0..needle.height {
                    for dx in (0..needle.width).step_by(64) {
                        let mask = u64::MAX >> (64 - (needle.width - dx).min(64));
                        let bits = self.word(x + dx, y + dy) & mask;
                        shared += (bits & needle.word(dx, dy)).count_ones();
                        total += bits.count_ones();
                    }
                }
                let total = f64::from(total);
                let dot = area * f64::from(shared) - total * on;
                if dot > 0.0 && dot * dot >= threshold * threshold * norm * total * (area - total) {
                    return Some(center);
                }
            }
        }
        None
    }

    fn word(&self, x: usize, y: usize) -> u64 {
        let i = y * self.stride + x / 64;
        let shift = x % 64;
        if shift == 0 {
            self.words[i]
        } else {
            (self.words[i] >> shift) | (self.words[i + 1] << (64 - shift))
        }
    }
}

struct Glyph {
    width: usize,
    height: usize,
    pixels: Vec<(u64, u64)>,
    count: u64,
}

impl Glyph {
    fn new(source: &RgbaImage, scale: f64, masked: bool, filter: Filter) -> Option<Self> {
        let (w, h) = source.dimensions();
        let width = ((w as f64 * scale).round_ties_even() as usize).max(1);
        let height = h as usize;
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        let bits = Binary::new(width, height, |x, y| {
            let center = ((x as f64 + 0.5) * w as f64 / width as f64 - 0.5).max(0.0);
            let i = center as u32;
            let a = source[(i, y as u32)];
            let b = source[((i + 1).min(w - 1), y as u32)];
            let rgb = std::array::from_fn(|c| {
                (a[c] as f64 + (b[c] as f64 - a[c] as f64) * center.fract()).round() as u8
            });
            if !filter.accepts(rgb) {
                return false;
            }
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
            true
        });
        let width = right.checked_sub(left)?;
        let height = bottom.checked_sub(top)?;
        let mut pixels = Vec::with_capacity(height * width.div_ceil(64));
        let mut count = 0;
        for y in top..bottom {
            for x in (left..right).step_by(64) {
                let mut mask = 0;
                for i in 0..(right - x).min(64) {
                    let col = (x + i) * w as usize / bits.width;
                    if !masked || source[(col as u32, y as u32)][3] > 128 {
                        mask |= 1 << i;
                    }
                }
                let word = bits.word(x, y) & mask;
                count += word.count_ones() as u64;
                pixels.push((word, mask));
            }
        }
        (count > 0).then_some(Self {
            width,
            height,
            pixels,
            count,
        })
    }

    // TM_CCORR_NORMED on binary images reduces to the number of shared
    // foreground pixels divided by the geometric mean of the two counts.
    fn best(&self, frame: &Binary) -> Option<(usize, usize, f64)> {
        let mut best = None;
        let mut score = -1.0;
        let stride = self.width.div_ceil(64);
        for y in 0..=frame.height.checked_sub(self.height)? {
            for x in 0..=frame.width.checked_sub(self.width)? {
                let (mut shared, mut total) = (0u64, 0u64);
                for (dy, row) in self.pixels.chunks_exact(stride).enumerate() {
                    for (i, &(word, mask)) in row.iter().enumerate() {
                        let patch = frame.word(x + i * 64, y + dy) & mask;
                        shared += (patch & word).count_ones() as u64;
                        total += patch.count_ones() as u64;
                    }
                }
                if total == 0 {
                    continue;
                }
                let value = shared as f64 / (total as f64 * self.count as f64).sqrt();
                if value > score {
                    score = value;
                    best = Some((x, y, score));
                    if score == 1.0 {
                        return best;
                    }
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn crops_edges_and_matches_across_word_boundaries() {
        let shape = |x: usize, y: usize| x == 0 || x == 64 || x == y;
        let source = RgbaImage::from_fn(69, 7, |x, y| {
            let lit = (2..67).contains(&x)
                && (1..6).contains(&y)
                && shape(x as usize - 2, y as usize - 1);
            Rgba([if lit { 255 } else { 0 }; 4])
        });
        let glyph = Glyph::new(&source, 1.0, false, Filter::Gray(210)).unwrap();
        let frame = Binary::new(128, 8, |x, y| x >= 63 && y >= 3 && shape(x - 63, y - 3));
        assert_eq!(glyph.best(&frame), Some((63, 3, 1.0)));
        assert!(glyph.best(&Binary::new(128, 8, |_, _| false)).is_none());
    }

    #[test]
    fn alpha_masks_exclude_background_from_norm() {
        let mut source = RgbaImage::from_pixel(3, 1, Rgba([255, 0, 0, 255]));
        source[(1, 0)] = Rgba([0, 0, 0, 0]);
        let filter = Filter::Color([[0, 255, 255], [0, 255, 255]]);
        let frame = Binary::new(3, 1, |_, _| true);
        let masked = Glyph::new(&source, 1.0, true, filter).unwrap();
        assert_eq!(masked.best(&frame), Some((0, 0, 1.0)));
        let plain = Glyph::new(&source, 1.0, false, filter).unwrap();
        assert!((plain.best(&frame).unwrap().2 - (2.0_f64 / 3.0).sqrt()).abs() < 1e-8);
    }
}
