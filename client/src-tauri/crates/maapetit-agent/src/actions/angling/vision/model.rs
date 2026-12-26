//! Keep the desktop host on the same preprocessing, box decoder and reticle
//! classifier as the touch client. ORT owns outputs until the callback returns.
use super::Result;
use ort::{session::Session, value::TensorRef};
use petit_hud::{self as hud, Fish, Label, ReticleCandidate, ReticleState, AREA, VIEW_BYTES};
use std::path::Path;

const SHAPE_ERROR: &str = "钓鱼模型输出与预期不符。";
const INPUT_ERROR: &str = "无法构造钓鱼模型输入。";

pub(super) struct Model {
    session: Session,
    input: Vec<f32>,
    shape: [usize; 4],
}

impl Model {
    pub(super) fn open(path: &Path, width: usize, height: usize, threads: usize) -> Result<Self> {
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

    pub(super) fn fish(
        &mut self,
        bgra: &[u8],
        decode: fn(&hud::FishOutput) -> Vec<Fish>,
    ) -> Result<Vec<Fish>> {
        hud::fish_tensor(bgra, &mut self.input).ok_or(INPUT_ERROR)?;
        self.infer(&[1, 6, 5040], |v| {
            let planes = v
                .as_chunks::<5040>()
                .0
                .try_into()
                .map_err(|_| SHAPE_ERROR)?;
            Ok(decode(planes))
        })
    }

    pub(super) fn segment(
        &mut self,
        bgra: &[u8],
        decode: impl FnOnce(&hud::Tensor) -> Vec<u8>,
    ) -> Result<Vec<u8>> {
        let view: &[u8; VIEW_BYTES] = bgra.try_into().map_err(|_| INPUT_ERROR)?;
        let planes = self
            .input
            .as_chunks_mut::<AREA>()
            .0
            .try_into()
            .map_err(|_| INPUT_ERROR)?;
        hud::preprocess_shore(view, planes);
        self.infer(&[1, 3, 192, 320], |v| {
            let logits = v
                .as_chunks::<AREA>()
                .0
                .try_into()
                .map_err(|_| SHAPE_ERROR)?;
            Ok(decode(logits))
        })
    }

    pub(super) fn inland(&mut self, bgra: &[u8]) -> Result<Vec<u8>> {
        if self.shape[3] == 320 {
            return self.segment(bgra, |planes| super::inland::decode(planes, None));
        }
        super::inland::prepare(bgra, &mut self.input);
        self.infer(&[1, 4, 288, 480], |data| {
            let planes = data.as_chunks::<{ 480 * 288 }>().0;
            Ok(super::inland::decode(
                planes.first_chunk().ok_or(SHAPE_ERROR)?,
                Some(&planes[3]),
            ))
        })
    }

    pub(super) fn classify(
        &mut self,
        bgra: &[u8],
        mut ring: ReticleCandidate,
    ) -> Result<Option<ReticleCandidate>> {
        hud::bobber_tensor(bgra, [ring.cx, ring.cy], &mut self.input).ok_or(INPUT_ERROR)?;
        self.infer(&[1, 4], |logits| {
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
