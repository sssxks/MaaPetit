//! Short HUD labels and price lines in an already captured ARGB frame.

#[derive(Clone, Copy)]
pub struct TextLine<'a> {
    pixels: &'a [u32],
    stride: usize,
    width: usize,
    height: usize,
}

/// A small owned crop for OCR that can outlive a mapped or reused frame.
pub struct TextCrop {
    pixels: Vec<u32>,
    width: usize,
    height: usize,
}

impl TextCrop {
    pub fn line(&self) -> TextLine<'_> {
        TextLine {
            pixels: &self.pixels,
            stride: self.width,
            width: self.width,
            height: self.height,
        }
    }
}

impl<'a> TextLine<'a> {
    pub fn freeze(&self) -> TextCrop {
        let mut pixels = Vec::with_capacity(self.width * self.height);
        for row in self.pixels.chunks(self.stride).take(self.height) {
            pixels.extend_from_slice(&row[..self.width]);
        }
        TextCrop {
            pixels,
            width: self.width,
            height: self.height,
        }
    }

    pub fn crop(
        pixels: &'a [u32],
        stride: usize,
        [x, y, right, bottom]: [usize; 4],
    ) -> Option<Self> {
        if stride == 0
            || x >= right
            || y >= bottom
            || right > stride
            || bottom > pixels.len() / stride
        {
            return None;
        }
        let pixels = &pixels[y * stride + x..];
        Some(Self {
            pixels,
            stride,
            width: right - x,
            height: bottom - y,
        })
    }

    pub fn model_width(&self) -> usize {
        ((self.width as f64 * 48. / self.height as f64).round() as usize).clamp(8, 832)
    }

    /// Bilinear sampling at pixel centers, then BGR normalization. A variable
    /// width keeps short numbers cheap without padding every line to a title.
    pub fn write(&self, tensor: &mut [f32]) -> bool {
        let width = self.model_width();
        if tensor.len() != 3 * 48 * width {
            return false;
        }
        let sample = |i: usize, from: usize, to: usize| {
            let x = ((i as f64 + 0.5) * from as f64 / to as f64 - 0.5).clamp(0., (from - 1) as f64);
            let l = x as usize;
            (
                l,
                (l + 1).min(from - 1),
                ((x - l as f64) * 256.).round_ties_even() as u32,
            )
        };
        let taps: Vec<_> = (0..width).map(|x| sample(x, self.width, width)).collect();
        for y in 0..48 {
            let (top, bottom, b) = sample(y, self.height, 48);
            for (x, &(left, right, a)) in taps.iter().enumerate() {
                for c in 0..3 {
                    let p =
                        |y: usize, x: usize| (self.pixels[y * self.stride + x] >> (8 * c)) & 255;
                    let row = |j| p(j, left) * (256 - a) + p(j, right) * a;
                    let value = (row(top) * (256 - b) + row(bottom) * b + 32768) >> 16;
                    tensor[(c * 48 + y) * width + x] = value as f32 / 127.5 - 1.;
                }
            }
        }
        true
    }
}

/// Greedy CTC decoding, preserving the first probability of each nonblank run.
/// A blank separates equal consecutive glyphs.
pub fn ctc(scores: &[f32], classes: usize) -> Vec<(usize, f32)> {
    if classes == 0 || !scores.len().is_multiple_of(classes) {
        return Vec::new();
    }
    let mut tokens = Vec::new();
    let mut last = 0;
    for row in scores.chunks_exact(classes) {
        let mut best = 0;
        for i in 1..row.len() {
            if row[i] > row[best] {
                best = i;
            }
        }
        if best != 0 && best != last {
            tokens.push((best, row[best]));
        }
        last = best;
    }
    tokens
}

/// Alphabet used by the general OCR recognizer. Class zero is the CTC blank.
pub struct Alphabet<'a> {
    keys: Vec<&'a str>,
}

impl<'a> Alphabet<'a> {
    pub fn new(keys: &'a str) -> Self {
        let mut entries = vec![""];
        entries.extend(keys.trim_start_matches('\u{feff}').lines());
        entries.push(" ");
        Self { keys: entries }
    }
    pub fn classes(&self) -> usize {
        self.keys.len()
    }

    pub fn recognize(&self, scores: &[f32], threshold: f32) -> Option<String> {
        let mut text = String::new();
        for (i, confidence) in ctc(scores, self.classes()) {
            let key = self.keys[i];
            if key != " " && (!confidence.is_finite() || confidence < threshold) {
                return None;
            }
            text.push_str(key);
        }
        (!text.trim().is_empty()).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_crop_with_a_stride_matches_the_toast_resampler() {
        let data: Vec<_> = (0u32..24 * 121).map(|n| n.wrapping_mul(345617)).collect();
        let crop = super::TextLine::crop(&data, 121, [13, 0, 105, 24]).unwrap();
        let mut tensor = vec![0.; 3 * 48 * 184];
        assert!(crop.write(&mut tensor));
        let frozen = crop.freeze();
        let mut owned = vec![0.; tensor.len()];
        assert!(frozen.line().write(&mut owned));
        assert_eq!(owned, tensor);
        let mut expected = vec![0.; tensor.len()];
        let packed: Vec<_> = data
            .as_chunks::<121>()
            .0
            .iter()
            .flat_map(|r| r[13..105].iter().copied())
            .collect();
        assert!(crate::catch_input(&packed, &mut expected));
        assert!(
            tensor
                .iter()
                .zip(&expected)
                .all(|(a, b)| (a - b).abs() < 0.00001)
        );
    }

    #[test]
    fn collapse_before_thresholding_and_keep_the_first_of_tied_classes() {
        let rows = [
            [0.1, 0.5, 0.4],
            [0.0, 0.9, 0.1],
            [0.8, 0.2, 0.0],
            [0.0, 0.5, 0.5],
            [0.1, 0.0, 0.9],
        ];
        assert_eq!(
            super::ctc(rows.as_flattened(), 3),
            [(1, 0.5), (1, 0.5), (2, 0.9)]
        );
    }
}
