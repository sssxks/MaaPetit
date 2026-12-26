use super::{capture, wait, History, Result, Session};
use crate::actions::{
    vision::{Frame, TextHit},
    zh,
};
use maa_framework::{common::Rect, sys};
use petit_game::shop::{
    detect_yellow_selection_box, extract_selected_card_item_name, extract_shop_item_name, OcrBox,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

type Point = (i32, i32);
const TITLES: [&str; 4] = ["备忘所需", "杂货小物", "缤纷园艺", "星球建设"];

#[derive(Deserialize)]
#[serde(untagged)]
enum Scope {
    All(String),
    Cells(Vec<(usize, usize)>),
}

#[derive(Deserialize)]
pub(super) struct Probe {
    settle_s: Option<f64>,
    hover_s: Option<f64>,
    title_timeout_s: Option<f64>,
    title_interval_s: Option<f64>,
    scan: Option<BTreeMap<String, Scope>>,
}

pub(super) fn compact(text: &str) -> String {
    zh::normalize(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn title(mut hits: Vec<TextHit>, name: &str) -> Option<Point> {
    hits.sort_by_key(|h| (h.rect.x, h.rect.y));
    let mut clusters: Vec<(Rect, String)> = Vec::new();
    for hit in hits {
        let r = hit.rect;
        if r.width <= 0 || r.height <= 0 {
            continue;
        }
        let text = compact(&hit.text);
        if let Some((b, words)) = clusters.iter_mut().find(|(b, _)| {
            r.x - (b.x + b.width) <= 30 && r.y + r.height > b.y && r.y < b.y + b.height
        }) {
            b.width = b.width.max(r.x + r.width - b.x);
            let bottom = (b.y + b.height).max(r.y + r.height);
            b.y = b.y.min(r.y);
            b.height = bottom - b.y;
            words.push_str(&text);
        } else {
            clusters.push((r, text));
        }
    }
    clusters
        .into_iter()
        .find(|(_, s)| s.contains(name))
        .map(|(b, _)| (b.x + b.width / 2, b.y + b.height / 2))
}

fn grid(matches: Vec<Rect>) -> Vec<Vec<Point>> {
    let mut points: Vec<Point> = matches
        .into_iter()
        .map(|b| (b.x + b.width / 2, b.y + b.height / 2))
        .collect();
    points.sort_by_key(|&(x, y)| (y, x));
    let mut rows: Vec<Vec<Point>> = Vec::new();
    for point in points {
        if let Some(row) = rows.last_mut() {
            let sum: i32 = row.iter().map(|p| p.1).sum();
            if (point.1 * row.len() as i32 - sum).unsigned_abs() <= 40 * row.len() as u32 {
                row.push(point);
                continue;
            }
        }
        rows.push(vec![point]);
    }
    for row in &mut rows {
        row.sort_by_key(|p| p.0);
    }
    rows
}

pub(super) struct Item {
    pub(super) name: Option<String>,
    texts: Vec<String>,
    method: &'static str,
}

fn read(frame: &Frame<'_>, roi: [i32; 4], selected: bool) -> Result<Item> {
    let hits = frame.ocr(roi).ok_or("商品文字识别失败。")?;
    let boxes: Vec<_> = hits
        .iter()
        .map(|h| OcrBox {
            text: zh::normalize(&h.text),
            x: h.rect.x,
            y: h.rect.y,
            w: h.rect.width,
            h: h.rect.height,
        })
        .collect();
    let (name, method) = if selected {
        (extract_selected_card_item_name(&boxes), "yellow_card")
    } else {
        (extract_shop_item_name(&boxes), "fallback")
    };
    let name = name.filter(|s| {
        !matches!(
            s.as_str(),
            "格连" | "打开货柜" | "进入格连商店" | "回收服饰" | "查看展牌"
        )
    });
    Ok(Item {
        name,
        texts: hits.into_iter().map(|h| h.text).collect(),
        method,
    })
}

pub(super) fn recognize(frame: &Frame<'_>) -> Result<Item> {
    if let Some((x, y, w, h)) = detect_yellow_selection_box(frame.bgr(), 1280, 720, 3) {
        let card = read(frame, [x, y, w, h], true)?;
        if card.name.is_some() {
            return Ok(card);
        }
    }
    read(frame, [614, 180, 666, 446], false)
}

fn hover(session: &Session<'_>, (x, y): Point) -> Result<()> {
    let (controller, window) = session.foreground().ok_or(super::FOCUS)?;
    // SAFETY: controller is borrowed from this callback. No button is down.
    let job = unsafe { sys::MaaControllerPostTouchMove(controller.raw(), 0, x, y, 0) };
    if !controller.wait(job).succeeded() || !window.active() {
        return Err(super::FOCUS);
    }
    Ok(())
}

impl Probe {
    pub(super) fn run(
        &self,
        session: &Session<'_>,
        history: &History,
        mut remember: impl FnMut(String),
    ) -> Result<()> {
        let settle = super::seconds(self.settle_s.unwrap_or(0.8))?;
        let hover_delay = super::seconds(self.hover_s.unwrap_or(0.5))?;
        let timeout = super::seconds(self.title_timeout_s.unwrap_or(5.))?;
        let interval =
            super::seconds(self.title_interval_s.unwrap_or(0.2))?.max(Duration::from_millis(50));
        let titles: Vec<_> = TITLES
            .into_iter()
            .filter(|&name| self.scan.as_ref().is_none_or(|map| map.contains_key(name)))
            .collect();
        let mut positions = Vec::new();
        let mut records = Vec::new();
        let mut opened = false;
        'tab: for &name in &titles {
            let scope = self.scan.as_ref().and_then(|m| m.get(name));
            let start = Instant::now();
            loop {
                let hits = capture(session)?
                    .ocr([560, 70, 680, 60])
                    .ok_or("无法识别商店标签。")?;
                if let Some((x, y)) = title(hits, name) {
                    if !session.click(x, y) {
                        return Err(super::FOCUS);
                    }
                    opened = true;
                    break;
                }
                if start.elapsed() >= timeout {
                    continue 'tab;
                }
                wait(session, interval)?;
            }
            wait(session, settle)?;
            let frame = capture(session)?;
            let icons = frame
                .find_templates("exploration/shop_coin_icon.png", [537, 144, 743, 576], 0.88)
                .ok_or("无法检测商品金币图标。")?;
            for (row, cards) in grid(icons).into_iter().enumerate() {
                for (col, center) in cards.into_iter().enumerate() {
                    let wanted = match scope {
                        None => true,
                        Some(Scope::All(v)) => v.eq_ignore_ascii_case("all") || v == "*",
                        Some(Scope::Cells(pairs)) => pairs.contains(&(row, col)),
                    };
                    if !wanted {
                        continue;
                    }
                    hover(session, center)?;
                    wait(session, hover_delay)?;
                    let item = recognize(&capture(session)?)?;
                    positions.push(center);
                    records.push(json!({"title":name,"row":row,"col":col,"center":center,
                        "item_name":item.name,"raw_texts":item.texts,"method":item.method}));
                    if let Some(name) = item.name {
                        remember(name);
                    }
                }
            }
        }
        history.add(json!({"titles":titles,"pending_positions":positions,"items":records}));
        if !opened {
            return Err("未识别到任何商店标签标题。");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merge_title_fragments_and_assign_row_then_column() {
        let rect = |x, y| Rect {
            x,
            y,
            width: 40,
            height: 20,
        };
        let hit = |x, s: &str| TextHit {
            rect: rect(x, 84),
            score: 1.,
            text: s.into(),
        };
        assert_eq!(
            title(
                vec![hit(702, "星 球"), hit(750, "建设"), hit(860, "杂货小物")],
                "星球建设"
            ),
            Some((746, 94))
        );
        assert_eq!(
            title(vec![hit(702, "星球"), hit(805, "建设")], "星球建设"),
            None
        );
        assert_eq!(
            grid(vec![rect(880, 300), rect(990, 175), rect(880, 188)]),
            [vec![(900, 198), (1010, 185)], vec![(900, 310)]]
        );
    }
}
