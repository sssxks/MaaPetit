use super::Result;
use petit_onnx::Segmenter;

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Version {
    Classic,
    V6,
    #[default]
    V7,
}

impl Version {
    pub(super) fn load(self, root: &std::path::Path) -> Result<Segmenter> {
        let path = root.join("model/inland");
        let load = |file: &str| Segmenter::four_classes(&path.join(file));
        let optional = match self {
            Self::Classic => Some(Segmenter::three_classes(&path.join("inland_seg_v4.onnx"))),
            Self::V6 => Some(load("inland_seg_v6.onnx")),
            Self::V7 => None,
        };
        match optional {
            Some(Ok(model)) => return Ok(model),
            Some(Err(_)) => crate::actions::message::write(
                "MaaPetit_InlandLakeFishing",
                "所选内陆白线模型不可用，改用默认 v7 模型。",
            ),
            None => {}
        }
        load("inland_seg.onnx")
    }
}
