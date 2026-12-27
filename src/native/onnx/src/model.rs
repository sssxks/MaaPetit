//! Keep the desktop host on the same preprocessing, box decoder and reticle
//! classifier as the touch client. ORT owns outputs until the callback returns.
use ort::{session::Session, value::TensorRef};
use petit_hud::{
    self as hud, AREA, Fish, Label, ReticleCandidate, ReticleDetector, ReticleState, VIEW_BYTES,
};
use std::path::Path;

type Result<T> = std::result::Result<T, &'static str>;

const SHAPE_ERROR: &str = "钓鱼模型输出与预期不符。";
const INPUT_ERROR: &str = "无法构造钓鱼模型输入。";

struct Model {
    session: Session,
    input: Vec<f32>,
    shape: [usize; 4],
}

impl Model {
    fn open(path: &Path, width: usize, height: usize, threads: usize) -> Result<Self> {
        let session = Session::builder()
            .map_err(|_| "无法创建钓鱼推理环境。")?
            .with_intra_threads(threads)
            .map_err(|_| "无法创建钓鱼模型推理会话。")?
            .commit_from_file(path)
            .map_err(|_| "无法加载钓鱼识别模型。")?;
        Ok(Self {
            session,
            input: vec![0.; 3 * width * height],
            shape: [1, 3, height, width],
        })
    }

    fn infer<T>(
        &mut self,
        expected: &[i64],
        decode: impl FnOnce(&[f32]) -> Result<T>,
    ) -> Result<T> {
        let tensor = TensorRef::from_array_view((self.shape, self.input.as_slice()))
            .map_err(|_| INPUT_ERROR)?;
        let output = self
            .session
            .run(ort::inputs![tensor])
            .map_err(|_| "钓鱼模型推理失败。")?;
        if output.len() != 1 {
            return Err(SHAPE_ERROR);
        }
        let (shape, data) = output[0]
            .try_extract_tensor::<f32>()
            .map_err(|_| SHAPE_ERROR)?;
        if &shape[..] != expected || data.iter().any(|x| !x.is_finite()) {
            return Err(SHAPE_ERROR);
        }
        decode(data)
    }
}

pub struct FishDetector {
    model: Model,
}

impl FishDetector {
    pub fn load(root: &Path) -> Result<Self> {
        Model::open(&root.join("model/fish/fish_det.onnx"), 640, 384, 3).map(|model| Self { model })
    }

    pub fn detect(
        &mut self,
        bgra: &[u8],
        decode: impl FnOnce(&hud::FishOutput) -> Vec<Fish>,
    ) -> Result<Vec<Fish>> {
        hud::fish_tensor(bgra, &mut self.model.input).ok_or(INPUT_ERROR)?;
        self.model.infer(&[1, 6, 5040], |v| {
            let planes = v
                .as_chunks::<5040>()
                .0
                .try_into()
                .map_err(|_| SHAPE_ERROR)?;
            Ok(decode(planes))
        })
    }
}

pub struct Segmenter {
    model: Model,
}

impl Segmenter {
    pub fn three_classes(path: &Path) -> Result<Self> {
        Model::open(path, 320, 192, 2).map(|model| Self { model })
    }

    pub fn four_classes(path: &Path) -> Result<Self> {
        Model::open(path, 480, 288, 2).map(|model| Self { model })
    }

    pub fn segment(
        &mut self,
        bgra: &[u8],
        decode: impl FnOnce(&hud::Tensor) -> Vec<u8>,
    ) -> Result<Vec<u8>> {
        if self.model.shape[3] != 320 {
            return Err(INPUT_ERROR);
        }
        let view: &[u8; VIEW_BYTES] = bgra.try_into().map_err(|_| INPUT_ERROR)?;
        let planes = self
            .model
            .input
            .as_chunks_mut::<AREA>()
            .0
            .try_into()
            .map_err(|_| INPUT_ERROR)?;
        hud::preprocess_shore(view, planes);
        self.model.infer(&[1, 3, 192, 320], |v| {
            let logits = v
                .as_chunks::<AREA>()
                .0
                .try_into()
                .map_err(|_| SHAPE_ERROR)?;
            Ok(decode(logits))
        })
    }

    pub fn inland(&mut self, bgra: &[u8]) -> Result<Vec<u8>> {
        if self.model.shape[3] == 320 {
            return self.segment(bgra, |planes| super::inland::decode(planes, None));
        }
        if bgra.len() != VIEW_BYTES {
            return Err(INPUT_ERROR);
        }
        super::inland::prepare(bgra, &mut self.model.input);
        self.model.infer(&[1, 4, 288, 480], |data| {
            let planes = data.as_chunks::<{ 480 * 288 }>().0;
            Ok(super::inland::decode(
                planes.first_chunk().ok_or(SHAPE_ERROR)?,
                Some(&planes[3]),
            ))
        })
    }
}

pub struct Reticle {
    rings: ReticleDetector,
    model: Model,
}

impl Reticle {
    pub fn load(root: &Path) -> Result<Self> {
        const TEMPLATE_ERROR: &str = "无法读取抛竿准星模板。";
        let pattern = |file: &str| -> Result<Vec<u8>> {
            let image = image::open(root.join("image/fishing").join(file))
                .map_err(|_| TEMPLATE_ERROR)?
                .into_luma8();
            if image.dimensions() != (30, 36) {
                return Err(TEMPLATE_ERROR);
            }
            Ok(image.into_raw())
        };
        let rings = ReticleDetector::desktop(
            &pattern("cast_bobber_miss.png")?,
            &pattern("cast_bobber_hit.png")?,
        )
        .ok_or(TEMPLATE_ERROR)?;
        let model = Model::open(&root.join("model/coastal/reticle_cls.onnx"), 96, 96, 1)?;
        Ok(Self { rings, model })
    }

    pub fn locate(&mut self, view: &[u8]) -> Result<Option<ReticleCandidate>> {
        if view.len() != VIEW_BYTES {
            return Err(INPUT_ERROR);
        }
        for proposal in self.rings.candidates(view) {
            if let Some(hit) = self.classify(view, proposal)? {
                return Ok(Some(hit));
            }
        }
        Ok(None)
    }

    pub fn classify(
        &mut self,
        bgra: &[u8],
        mut ring: ReticleCandidate,
    ) -> Result<Option<ReticleCandidate>> {
        hud::bobber_tensor(bgra, [ring.cx, ring.cy], &mut self.model.input).ok_or(INPUT_ERROR)?;
        self.model.infer(&[1, 4], |logits| {
            let (label, confidence) = best_label(logits.try_into().map_err(|_| SHAPE_ERROR)?);
            let Some(state) = hud::classify_reticle(ring.state, label, confidence) else {
                return Ok(None);
            };
            ring.state = state;
            if state == ReticleState::Red {
                ring.score = confidence;
            }
            Ok(Some(ring))
        })
    }
}

fn best_label(logits: &[f32; 4]) -> (Label, f64) {
    const ORDER: [Label; 4] = [Label::None, Label::Miss, Label::Solid, Label::Red];
    let mut best = 0;
    for i in 1..4 {
        if logits[i] > logits[best] {
            best = i;
        }
    }
    let sum = logits
        .iter()
        .map(|&x| f64::from(x - logits[best]).exp())
        .sum::<f64>();
    (ORDER[best], 1. / sum)
}

#[test]
fn class_tie_and_large_logits() {
    assert_eq!(best_label(&[1000.; 4]), (Label::None, 0.25));
    let (label, confidence) = best_label(&[0., 1., 1000., 1.]);
    assert_eq!(label, Label::Solid);
    assert!(confidence > 0.99);
}
