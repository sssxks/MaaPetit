use super::super::{center, zh, Point, Result, Roi, Screen};
use serde::Deserialize;

pub(super) const GRID: Roi = [870, 50, 325, 615];
const TITLE: Roi = [560, 175, 320, 165];
pub(super) const OPEN: Roi = [560, 395, 340, 150];
pub(super) const POSTCARD: Roi = [450, 515, 380, 145];

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Flying,
    Drifting,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Flying => "飞流星",
            Self::Drifting => "漂流星",
        }
    }

    fn template(self) -> &'static str {
        match self {
            Self::Flying => "ui/meteor_flying.png",
            Self::Drifting => "ui/meteor_drifting.png",
        }
    }

    // The icon is only a hint. Require the first detail line and the button
    // from the same frame, never a mention in the item description.
    pub(super) fn verify(self, frame: &impl Screen) -> Result<Point> {
        let mut lines = frame.read(TITLE)?;
        lines.sort_by_key(|hit| hit.rect.y);
        let mut lines = lines.iter().filter(|hit| !hit.text.trim().is_empty());
        let first = lines.next().ok_or("无法识别流星名称")?;
        if !(first.score >= 0.85 && token(&first.text) == self.name())
            || lines.any(|h| matches!(token(&h.text).as_str(), "飞流星" | "漂流星"))
        {
            return Err("物品名称与目标流星不符，未打开物品");
        }
        button(frame, OPEN, "打开")?.ok_or("未找到明确的「打开」按钮")
    }
}

pub(super) struct Options {
    kinds: &'static [Kind],
    max_open: u32,
}
impl Options {
    pub(super) fn parse(param: &str) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Params {
            meteor_types: String,
            max_open: u32,
        }
        let Params {
            meteor_types,
            max_open,
        } = serde_json::from_str(param).map_err(|_| "流星类型或打开上限无效，未打开物品")?;
        let kinds: &[Kind] = match meteor_types.trim().to_ascii_lowercase().as_str() {
            "all" => &[Kind::Flying, Kind::Drifting],
            "flying" | "飞流星" | "飛流星" => &[Kind::Flying],
            "drifting" | "漂流星" => &[Kind::Drifting],
            _ => return Err("流星类型无效，未打开物品"),
        };
        Ok(Self { kinds, max_open })
    }
    pub(super) fn limit(&self) -> u32 {
        match self.max_open {
            0 => 500,
            n => n.min(500),
        }
    }
    pub(super) fn candidate(&self, frame: &impl Screen) -> Option<(Kind, Point)> {
        self.kinds.iter().find_map(|&kind| {
            frame
                .locate(kind.template(), GRID, 0.80)
                .map(|pt| (kind, pt))
        })
    }
}

fn token(text: &str) -> String {
    zh::normalize(text).split_whitespace().collect()
}

pub(super) fn button(frame: &impl Screen, roi: Roi, name: &str) -> Result<Option<Point>> {
    let mut point = None;
    for hit in frame.read(roi)? {
        if token(&hit.text) == name {
            if point.is_some() || !(0.85..=1.0).contains(&hit.score) {
                return Err("按钮识别结果不确定，已停止");
            }
            point = Some(center(hit.rect));
        }
    }
    Ok(point)
}

pub(super) fn check_prompt(frame: &impl Screen) -> Result {
    let text = frame
        .read([300, 100, 680, 460])?
        .into_iter()
        .map(|h| token(&h.text))
        .collect::<String>()
        .to_ascii_lowercase();
    if [
        "背包已满",
        "空间不足",
        "清理背包",
        "无法打开",
        "超出上限",
        "已达上限",
        "inventoryisfull",
        "backpackisfull",
        "inventoryfull",
        "backpackfull",
    ]
    .iter()
    .any(|k| text.contains(k))
    {
        return Err("背包已满或物品无法打开，已停止");
    }
    if [
        "重新连接",
        "网络异常",
        "网络波动",
        "重新登录",
        "退出游戏",
        "返回登录",
        "确定退出",
        "离开游戏",
        "确认使用",
        "确定使用",
        "确认打开",
        "确定打开",
    ]
    .iter()
    .any(|k| text.contains(k))
    {
        return Err("检测到意外提示，已停止");
    }
    Ok(())
}
