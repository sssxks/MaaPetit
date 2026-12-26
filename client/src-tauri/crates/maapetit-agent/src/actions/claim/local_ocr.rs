use image::{
    imageops::{resize, FilterType},
    GrayImage, Luma,
};
use ort::{session::Session, value::Tensor};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub(in crate::actions) struct Reader {
    session: Session,
    labels: Vec<String>,
}

pub(in crate::actions) fn crop(pixels: &[u8], [x, y, w, h]: [usize; 4]) -> GrayImage {
    GrayImage::from_fn(w as u32, h as u32, |col, row| {
        let i = ((y + row as usize) * 1280 + x + col as usize) * 3;
        let [b, g, r] = [pixels[i], pixels[i + 1], pixels[i + 2]].map(u32::from);
        Luma([((29 * b + 150 * g + 77 * r + 128) >> 8) as u8])
    })
}

fn uid(text: &str) -> Option<String> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let upper = compact.to_ascii_uppercase();
    let digits = upper
        .strip_prefix("UID")?
        .trim_start_matches([':', '：', '.', '-', ';']);
    (digits.len() == 9 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("CN:{digits}"))
}

impl Reader {
    pub(in crate::actions) fn account(&mut self, pixels: &[u8]) -> Option<String> {
        if pixels.len() != 1280 * 720 * 3 {
            return None;
        }
        for roi in [
            [1140, 700, 140, 20],
            [1140, 705, 140, 15],
            [1150, 701, 126, 19],
        ] {
            if let Some(key) = self.line(&crop(pixels, roi)).and_then(|line| uid(&line)) {
                return Some(key);
            }
        }
        None
    }

    pub(in crate::actions) fn load() -> Option<Self> {
        let sdk = env::var_os("MAAFW_BINARY_PATH")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                env::current_exe()
                    .ok()
                    .map(|exe| exe.with_file_name("maafw"))
            })?;
        Self::from_dir(&sdk, Path::new("resource/model/ocr"))
    }

    fn from_dir(sdk: &Path, model: &Path) -> Option<Self> {
        ort::init_from(sdk.join("onnxruntime_maa.dll"))
            .ok()?
            .commit();
        let session = Session::builder()
            .ok()?
            .with_intra_threads(2)
            .ok()?
            .commit_from_file(model.join("rec.onnx"))
            .ok()?;
        let keys = fs::read_to_string(model.join("keys.txt")).ok()?;
        let labels = std::iter::once("")
            .chain(keys.lines())
            .chain([" "])
            .map(str::to_owned)
            .collect();
        Some(Self { session, labels })
    }

    pub(in crate::actions) fn line(&mut self, line: &GrayImage) -> Option<String> {
        self.line_above(line, 0.85)
    }

    pub(in crate::actions) fn line_above(
        &mut self,
        line: &GrayImage,
        minimum: f32,
    ) -> Option<String> {
        self.lines(std::slice::from_ref(line), 320, minimum)?.pop()
    }

    /// Keep one CTC sequence per number. A narrow row avoids expanding
    /// every price to a 320-pixel text line with 18,710 classes per step.
    pub(in crate::actions) fn digits(&mut self, lines: &[GrayImage]) -> Option<Vec<u32>> {
        self.lines(lines, 96, 0.98)?
            .iter()
            .map(|s| {
                let digits = s.trim();
                if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                digits.parse().ok()
            })
            .collect()
    }

    fn lines(&mut self, lines: &[GrayImage], floor: usize, minimum: f32) -> Option<Vec<String>> {
        if lines.is_empty() || lines.iter().any(|v| v.is_empty()) {
            return None;
        }
        let width = |line: &GrayImage| {
            ((f64::from(line.width()) * 48. / f64::from(line.height())).round() as usize).max(1)
        };
        let stride = lines.iter().map(width).max()?.max(floor);
        let stride = if floor == 96 {
            stride.next_multiple_of(8)
        } else {
            stride
        };
        let mut blob = vec![0f32; lines.len() * 3 * 48 * stride];
        for (sample, line) in blob.chunks_exact_mut(3 * 48 * stride).zip(lines) {
            let w = width(line);
            let image = resize(line, w as u32, 48, FilterType::Triangle);
            for (dst, src) in sample[..48 * stride]
                .chunks_exact_mut(stride)
                .zip(image.as_raw().chunks_exact(w))
            {
                for (v, &pixel) in dst.iter_mut().zip(src) {
                    *v = f32::from(pixel) / 127.5 - 1.;
                }
            }
            sample.copy_within(..48 * stride, 48 * stride);
            sample.copy_within(..48 * stride, 2 * 48 * stride);
        }
        let input = Tensor::from_array(([lines.len(), 3, 48, stride], blob)).ok()?;
        let output = self.session.run(ort::inputs![input]).ok()?;
        let (shape, scores) = output[0].try_extract_tensor::<f32>().ok()?;
        if shape.len() != 3
            || shape[0] != lines.len() as i64
            || shape[1] <= 0
            || shape[2] != self.labels.len() as i64
        {
            return None;
        }
        scores
            .chunks_exact(scores.len() / lines.len())
            .map(|row| decode(&self.labels, row, minimum))
            .collect()
    }
}

fn decode(labels: &[String], scores: &[f32], minimum: f32) -> Option<String> {
    let mut result = String::new();
    let mut sum = 0.;
    let mut count = 0;
    for (index, score) in petit_hud::ctc(scores, labels.len()) {
        let token = &labels[index];
        if !score.is_finite() || score < 0.85 {
            return None;
        }
        sum += score;
        count += 1;
        result.push_str(token);
    }
    if count == 0 || sum < minimum * count as f32 {
        return None;
    }
    Some(result)
}

#[cfg(test)]
pub(in crate::actions) fn test_reader() -> Reader {
    let sdk = PathBuf::from(env::var_os("MAAFW_BINARY_PATH").unwrap());
    Reader::from_dir(&sdk, &crate::test_support::resources().join("model/ocr"))
        .expect("load recognition model")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncertain_character_rejects_whole_line() {
        let labels = ["".into(), "A".into(), "B".into()];
        assert_eq!(
            decode(
                &labels,
                &[0., 1., 0., 0., 1., 0., 1., 0., 0., 0., 1., 0.],
                0.85
            )
            .as_deref(),
            Some("AA")
        );
        assert!(decode(&labels, &[0., 1., 0., 0., 0.3, 0.7], 0.85).is_none());
    }

    #[test]
    #[ignore = "requires MAAFW_BINARY_PATH containing the packaged runtime"]
    fn reads_bundled_visit_label_locally() {
        let mut reader = test_reader();
        let label =
            image::open(crate::test_support::resources().join("image/ui/star_code_visit.png"))
                .unwrap()
                .into_luma8();
        assert_eq!(reader.line(&label).as_deref(), Some("前往拜访"));
    }
}
#[test]
fn never_guess_a_missing_or_truncated_account() {
    assert!(uid("UID: 123456789").is_some());
    assert!(uid("uid：123 456 789").is_some());
    for input in [
        "123456789",
        "UID: 12345678",
        "UID:1234567890",
        "UID:123?56789",
    ] {
        assert!(uid(input).is_none());
    }
}
