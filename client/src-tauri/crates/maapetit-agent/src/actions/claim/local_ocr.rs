use image::{
    imageops::{resize, FilterType},
    GrayImage,
};
use ort::{session::Session, value::Tensor};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub(super) struct Reader {
    session: Session,
    labels: Vec<String>,
}

impl Reader {
    pub(super) fn load() -> Option<Self> {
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

    pub(super) fn line(&mut self, line: &GrayImage) -> Option<String> {
        if line.is_empty() {
            return None;
        }
        let width = (f64::from(line.width()) * 48. / f64::from(line.height())).round() as usize;
        let image = resize(line, width as u32, 48, FilterType::Triangle);
        let stride = width.max(320);
        let mut blob = vec![0f32; 3 * 48 * stride];
        for (dst, src) in blob
            .chunks_exact_mut(stride)
            .zip(image.as_raw().chunks_exact(width).cycle())
        {
            for (v, &pixel) in dst.iter_mut().zip(src) {
                *v = f32::from(pixel) / 127.5 - 1.;
            }
        }
        let input = Tensor::from_array(([1usize, 3, 48, stride], blob)).ok()?;
        let output = self.session.run(ort::inputs![input]).ok()?;
        let (shape, scores) = output[0].try_extract_tensor::<f32>().ok()?;
        if shape.len() != 3 || shape[0] != 1 || shape[2] != self.labels.len() as i64 {
            return None;
        }
        decode(&self.labels, scores)
    }
}

fn decode(labels: &[String], scores: &[f32]) -> Option<String> {
    let mut result = String::new();
    let mut previous = 0;
    for row in scores.chunks_exact(labels.len()) {
        let (index, &score) = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        if index != 0 && index != previous {
            if !score.is_finite() || score < 0.85 {
                return None;
            }
            result.push_str(&labels[index]);
        }
        previous = index;
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncertain_character_rejects_whole_line() {
        let labels = ["".into(), "A".into(), "B".into()];
        assert_eq!(
            decode(&labels, &[0., 1., 0., 0., 1., 0., 1., 0., 0., 0., 1., 0.]).as_deref(),
            Some("AA")
        );
        assert!(decode(&labels, &[0., 1., 0., 0., 0.3, 0.7]).is_none());
    }

    #[test]
    #[ignore = "requires MAAFW_BINARY_PATH containing the packaged runtime"]
    fn reads_bundled_visit_label_locally() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource");
        let sdk = PathBuf::from(env::var_os("MAAFW_BINARY_PATH").unwrap());
        let mut reader =
            Reader::from_dir(&sdk, &root.join("model/ocr")).expect("load recognition model");
        let label = image::open(root.join("image/ui/star_code_visit.png"))
            .unwrap()
            .into_luma8();
        assert_eq!(reader.line(&label).as_deref(), Some("前往拜访"));
    }
}
