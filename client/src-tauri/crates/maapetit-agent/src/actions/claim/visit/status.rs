use super::super::{zh, TextHit};
use super::{center, panel, Command, LineReader, Panel, Result, Screen, Ui, REDACT};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::actions) enum Kind {
    Progress,
    Success,
    Failure,
    WaitingResponse,
}

fn rejection(text: &str) -> Option<&'static str> {
    [
        (&["invalidstarcoderegion"][..], "星空码区服不匹配"),
        (
            &[
                "invalidstarcode",
                "incorrectstarcode",
                "starcodeinvalid",
                "starcodeisinvalid",
                "starcodeexpired",
                "starcodeisexpired",
                "码错误",
                "码无效",
                "码已无效",
                "码过期",
                "码已过期",
                "码不存在",
                "码失效",
                "码已失效",
                "码不正确",
                "码不可用",
                "无效的星空码",
                "无效的星旅码",
            ],
            "星空码错误或已过期",
        ),
        (
            &[
                "星球正在建设中",
                "星球仍在建设中",
                "星球还在建设中",
                "星球建设中",
            ],
            "目标星球正在建设中",
        ),
        (&["版本不一致"], "联机客户端版本不一致"),
        (
            &[
                "已关闭访问",
                "关闭了访问",
                "未开启访问",
                "未开放访问",
                "关闭外来",
                "禁止拜访",
                "禁止访问",
                "不允许访问",
                "不允许拜访",
            ],
            "目标星球未开放访问",
        ),
        (&["拒绝", "已被拒绝"], "拜访请求被拒绝"),
        (
            &[
                "正忙",
                "忙碌",
                "未回应",
                "未能回应",
                "没有回应",
                "未及时回应",
                "请求超时",
                "请求已超时",
                "已离线",
                "不在线",
            ],
            "对方正忙或未回应",
        ),
        (&["人数已满", "人数已达上限", "满员"], "目标星球人数已满"),
        (
            &["无法拜访", "无法访问", "拜访失败", "访问失败"],
            "当前无法拜访",
        ),
    ]
    .into_iter()
    .find_map(|(words, reason)| words.iter().any(|w| text.contains(w)).then_some(reason))
}

fn token(text: &str) -> String {
    zh::normalize(text)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub(in crate::actions) fn skip(hits: &[TextHit]) -> bool {
    let mut keys = Vec::new();
    let mut labels = Vec::new();
    for hit in hits {
        let (x, y) = center(hit.rect);
        if !(920..1280).contains(&x) || !(0..180).contains(&y) {
            continue;
        }
        match token(&hit.text).as_str() {
            "esc跳过" | "escskip" => return true,
            "esc" => keys.push((x, y)),
            "跳过" | "skip" => labels.push((x, y)),
            _ => {}
        }
    }
    keys.iter().any(|&(x, y)| {
        labels
            .iter()
            .any(|&(sx, sy)| (1..=140).contains(&(sx - x)) && (sy - y).abs() <= 24)
    })
}

pub(super) fn arrival(
    ui: &impl Ui,
    reader: &mut impl LineReader,
    report: &impl Fn(Kind, &str),
) -> Result {
    let start = Instant::now();
    let mut pending = false;
    let mut consecutive = 0;
    while start.elapsed() < Duration::from_secs(90) {
        let frame = ui.capture()?;
        let mut hits = frame.masked_read(REDACT, [0, 0, 1280, 720])?;
        hits.retain(|h| h.score >= 0.65);
        let text = hits.iter().map(|hit| token(&hit.text)).collect::<String>();
        if let Some(reason) = rejection(&text) {
            return Err(reason);
        }
        let waiting = [
            "访问请求已发",
            "拜访请求已发",
            "已发送访问请求",
            "已发送拜访请求",
        ]
        .iter()
        .any(|word| text.contains(word));
        if waiting && !pending {
            pending = true;
            report(Kind::WaitingResponse, "拜访请求已发出，等待对方回应");
        }
        if !waiting && Panel::detect(&frame, reader).is_none() {
            if skip(&hits) {
                ui.perform(Command::Key(27), 650)?;
                report(Kind::Success, "已识别并跳过到达动画");
                return Ok(());
            }
            if panel::home(&frame) {
                consecutive += 1;
                if consecutive >= 2 {
                    report(Kind::Success, "已连续识别到回家图标");
                    return Ok(());
                }
            } else {
                consecutive = 0;
            }
        } else {
            consecutive = 0;
        }
        ui.perform(Command::Wait, 300)?;
    }
    Err("等待拜访结果超时，未重复发送请求")
}
