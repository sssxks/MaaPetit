use std::{path::Path, time::Duration};

use maa_framework::context::Context;
use serde::Deserialize;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use super::super::{
    input::Session,
    key::{self, Binding},
    vision::{Frame, TextHit},
    zh,
};
use super::template::Template;

#[derive(Clone, Copy, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Tap,
    Hold,
    StepForward,
}

#[derive(Deserialize)]
struct Filter {
    #[serde(default)]
    mode: Mode,
    allow_pick: Option<bool>,
    allow_harvest: Option<bool>,
    allow_snowball: Option<bool>,
    allow_open: Option<bool>,
    #[serde(default, deserialize_with = "keywords")]
    whitelist: Vec<String>,
    #[serde(default, deserialize_with = "keywords")]
    blacklist: Vec<String>,
}

fn clean(label: &str) -> String {
    let mut word = zh::normalize(label);
    word.retain(|c| !c.is_whitespace() && !"·•:：".contains(c));
    word
}

fn keywords<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let text = String::deserialize(d)?;
    Ok(text
        .split(|c: char| c.is_whitespace() || ",，、;；".contains(c))
        .map(clean)
        .filter(|word| !word.is_empty())
        .collect())
}

impl Filter {
    fn allowed(&self, text: &str) -> bool {
        if text.is_empty() || self.blacklist.iter().any(|b| text.contains(b)) {
            return false;
        }
        let exact = match text {
            "拾取" => self.allow_pick.unwrap_or(true),
            "采摘" => self.allow_harvest.unwrap_or(false),
            "拾取雪球" => self.allow_snowball.unwrap_or(false),
            "打开" => self.allow_open.unwrap_or(false),
            _ => false,
        };
        exact || self.whitelist.iter().any(|w| text.contains(w))
    }
}

fn row(mut hits: Vec<TextHit>, cy: i32) -> String {
    hits.retain(|h| {
        !h.text.trim().is_empty() && (2 * h.rect.y + h.rect.height - 2 * cy).abs() <= 36
    });
    hits.sort_unstable_by_key(|h| h.rect.x);
    let mut text = String::new();
    let mut end = None;
    for hit in hits {
        if end.is_some_and(|right| hit.rect.x > right + 24) {
            break;
        }
        if hit.score < 0.65 {
            return String::new();
        }
        text.push_str(&hit.text);
        end = Some(hit.rect.x + hit.rect.width);
    }
    clean(&text)
}

pub(super) struct Pickup {
    badge: Template,
    filter: Filter,
    interact: Binding,
}

impl Pickup {
    pub(super) fn new(context: &Context) -> Option<Self> {
        Some(Self {
            badge: Template::load(Path::new("resource/image/exploration/interact_f.png"))?,
            filter: key::settings(context, "MaaPetit_Assist_PickupFilter")?,
            interact: key::resolve(context, "interact")?,
        })
    }

    fn label(&self, frame: &Frame<'_>) -> Option<String> {
        let (_, cy) = self.badge.center(
            frame.bgr().as_chunks::<3>().0,
            [830, 340, 50, 180],
            0.86,
            0.84,
        )?;
        // Read the entire pill. A "拾取" prefix alone would also match "拾取雪球".
        let text = row(frame.ocr([875, cy - 24, 195, 48])?, cy);
        self.filter.allowed(&text).then_some(text)
    }

    pub(super) fn tick(
        &self,
        session: &Session<'_>,
        frame: &Frame<'_>,
    ) -> Result<bool, &'static str> {
        let Some(label) = self.label(frame) else {
            return Ok(false);
        };
        let hold = Duration::from_millis(650);
        let duration = if matches!(self.filter.mode, Mode::Tap) {
            Duration::ZERO
        } else {
            hold
        };
        if !session.press(self.interact, duration) {
            return Err("拾取按键已中断");
        }
        if matches!(self.filter.mode, Mode::StepForward) {
            // SAFETY: inspect the virtual W key without taking ownership of a user-held press.
            let moving = unsafe { GetAsyncKeyState(i32::from(b'W')) } < 0;
            if !moving && !session.press(Binding::Key(b'W'), Duration::from_millis(220)) {
                return Err("前进已中断");
            }
            if !session.wait(Duration::from_millis(60)) {
                return Err("拾取已中断");
            }
            let next = session.capture().ok_or("拾取后无法截图")?;
            // The first interaction can replace the prompt with a shop, NPC or dialog.
            if (next.width(), next.height()) == (1280, 720)
                && self.label(&next).as_deref() == Some(&label)
                && !session.press(self.interact, hold)
            {
                return Err("重复拾取已中断");
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use maa_framework::common::Rect;
    fn hit(x: i32, y: i32, text: &str) -> TextHit {
        TextHit {
            rect: Rect {
                x,
                y,
                width: 30,
                height: 16,
            },
            score: 0.96,
            text: text.into(),
        }
    }
    #[test]
    fn independent_snowball_filter_handles_split_ocr() {
        let snow = row(
            vec![
                hit(927, 352, "雪球"),
                hit(880, 350, "拾取"),
                hit(920, 385, "箱子"),
            ],
            360,
        );
        let pick = row(vec![hit(880, 350, "拾取"), hit(955, 351, "其它")], 360);
        let filter: Filter = serde_json::from_str("{}").unwrap();
        assert_eq!(snow, "拾取雪球");
        assert!(!filter.allowed(&snow));
        assert!(filter.allowed(&pick));
    }
    #[test]
    fn exclusions_take_priority_over_configured_labels() {
        let filter: Filter = serde_json::from_str(
            r#"{"whitelist":"木材，石頭、雪","allow_open":true,"blacklist":" 打開; 雪球 "}"#,
        )
        .unwrap();
        assert!(filter.allowed("小石头"));
        assert!(!filter.allowed("打开"));
        assert!(!filter.allowed("拾取雪球"));
        assert!(!filter.allowed("对话"));
    }
}
