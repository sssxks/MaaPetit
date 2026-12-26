use std::{fs, io::Write, sync::LazyLock};

use chrono::{Local, SecondsFormat};
use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
use maa_framework::{common::Rect, context::Context, custom::ActionArgs};
use serde::{Deserialize, Serialize};

use super::{
    input, message,
    vision::{Frame, TextHit},
    zh,
};

#[derive(Default, Deserialize)]
struct Params {
    save_snapshot: Option<bool>,
    tag: Option<String>,
}

fn tag(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return "screen".to_owned();
    }
    value
        .chars()
        .take(32)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '一'..='鿿') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[derive(Deserialize)]
struct Labels {
    phone_apps: Vec<(String, Vec<String>)>,
    daily_mission_tiers: Vec<(String, Vec<String>)>,
}

static LABELS: LazyLock<Labels> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../../src/maapetit/agent/daily/labels.json"
    ))
    .expect("embedded app and mission labels")
});

#[derive(Serialize)]
struct Hit<'a> {
    text: &'a str,
    #[serde(rename = "box")]
    rect: &'a Rect,
    center: [i32; 2],
    score: f64,
}

#[derive(Serialize)]
struct Mission<'a> {
    text: &'a str,
    tier: &'static str,
    #[serde(rename = "box")]
    rect: &'a Rect,
}

#[derive(Serialize)]
struct Report<'a> {
    captured_at: String,
    tag: String,
    frame_size: [u32; 2],
    is_main_hud: bool,
    is_phone_open: bool,
    detected_phone_apps: Vec<&'static str>,
    detected_daily_missions: Vec<Mission<'a>>,
    ocr_count: usize,
    ocr_hits: Vec<Hit<'a>>,
}

fn analyze<'a>(hits: &'a [TextHit], frame_size: [u32; 2], tag: String) -> Report<'a> {
    let texts: Vec<_> = hits.iter().map(|h| zh::normalize(&h.text)).collect();
    let contains = |name: &str| texts.iter().any(|t| t.contains(name));
    let is_main_hud = [
        "手机",
        "背包",
        "地图",
        "络米足迹",
        "活动中心",
        "星订单",
        "小街角",
        "备忘录",
        "相机",
    ]
    .into_iter()
    .any(contains);
    let apps: Vec<_> = LABELS
        .phone_apps
        .iter()
        .filter(|(_, names)| names.iter().any(|n| contains(n)))
        .map(|(id, _)| id.as_str())
        .collect();
    let missions = hits
        .iter()
        .zip(texts)
        .filter_map(|(hit, text)| {
            let (tier, _) = LABELS
                .daily_mission_tiers
                .iter()
                .find(|(_, names)| names.iter().any(|name| text.contains(name)))?;
            Some(Mission {
                text: &hit.text,
                tier,
                rect: &hit.rect,
            })
        })
        .collect();
    let ocr_hits = hits
        .iter()
        .map(|hit| {
            let r = &hit.rect;
            Hit {
                text: &hit.text,
                rect: r,
                center: [r.x + r.width / 2, r.y + r.height / 2],
                score: (hit.score * 10000.).round() / 10000.,
            }
        })
        .collect();
    Report {
        captured_at: Local::now().to_rfc3339_opts(SecondsFormat::Secs, false),
        tag,
        frame_size,
        is_main_hud,
        is_phone_open: apps.len() >= 3,
        detected_phone_apps: apps,
        detected_daily_missions: missions,
        ocr_count: hits.len(),
        ocr_hits,
    }
}

fn save(frame: &Frame<'_>, report: &Report<'_>) -> Result<String, Box<dyn std::error::Error>> {
    let directory = crate::data_dir().join("debug/calibration");
    fs::create_dir_all(&directory)?;
    let stem = format!(
        "{}-{}",
        Local::now().format("%Y%m%d-%H%M%S-%6f"),
        report.tag
    );
    let mut rgb = frame.bgr().to_vec();
    for pixel in rgb.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
    }
    let mut png = tempfile::NamedTempFile::new_in(&directory)?;
    let [w, h] = report.frame_size;
    PngEncoder::new(png.as_file_mut()).write_image(&rgb, w, h, ExtendedColorType::Rgb8)?;
    let mut json = tempfile::NamedTempFile::new_in(&directory)?;
    serde_json::to_writer_pretty(&mut json, report)?;
    json.flush()?;
    png.persist_noclobber(directory.join(format!("{stem}.png")))?;
    json.persist_noclobber(directory.join(format!("{stem}.json")))?;
    Ok(format!(
        "，校准包已保存到 debug/calibration/{stem}.png 和同名 JSON"
    ))
}

fn inspect(
    session: &input::Session<'_>,
    params: Params,
) -> Result<String, Box<dyn std::error::Error>> {
    let frame = session.capture().ok_or("截图失败")?;
    let frame = frame.masked_uid().ok_or("无法遮挡 UID")?;
    let (w, h) = (frame.width() as u32, frame.height() as u32);
    let hits = frame
        .ocr([0, 0, w as i32, h as i32])
        .ok_or("OCR 识别失败")?;
    let report = analyze(&hits, [w, h], tag(params.tag.as_deref().unwrap_or("")));
    let note = if params.save_snapshot.unwrap_or(true) {
        save(&frame, &report)?
    } else {
        String::new()
    };
    Ok(format!(
        "画面自检完成：{w}×{h}，主界面={}，手机={}，OCR 命中 {} 条{note}。",
        report.is_main_hud,
        report.is_phone_open,
        hits.len()
    ))
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    let params = if args.param.is_empty() {
        Params::default()
    } else {
        let Ok(params) = serde_json::from_str(args.param) else {
            return false;
        };
        params
    };
    input::run(context, |session| {
        let result = inspect(session, params);
        let ok = result.is_ok();
        if !session.stopping() {
            let text = result.unwrap_or_else(|e| format!("画面自检失败：{e}"));
            message::notify(context, args.node_name, &text);
        }
        ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_apps_from_repeated_labels_and_keeps_raw_mission_text() {
        let hits = ["活動中心", "活動", "地圖", "奇物百貨", "釣魚生涯"].map(|text| TextHit {
            text: text.into(),
            rect: Rect {
                x: 12,
                y: 3,
                width: 31,
                height: 17,
            },
            score: 0.98765,
        });
        let report = analyze(&hits[..3], [1280, 720], tag(" "));
        assert!(!report.is_phone_open);
        let report = analyze(&hits, [1280, 720], tag("../自检"));
        assert_eq!(report.tag, "___自检");
        assert!(report.is_phone_open && report.is_main_hud);
        assert_eq!(report.detected_daily_missions[0].tier, "D");
        assert_eq!(report.detected_daily_missions[0].text, "釣魚生涯");
        assert_eq!(report.ocr_hits[0].center, [27, 11]);
    }
}
