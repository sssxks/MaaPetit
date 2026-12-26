use super::{
    signature::{self, Menu},
    zh, Frame,
};
use petit_flower::Bounds;
use serde::Deserialize;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    First,
    Single,
    Pause,
}

#[derive(Deserialize)]
pub(super) struct Settings {
    mode: Mode,
    skip_npc_menu: bool,
    blacklist: String,
}

pub(super) struct Policy {
    mode: Mode,
    blocked: Vec<String>,
}

fn clean(text: &str) -> String {
    zh::normalize(text)
        .chars()
        .filter(|&c| !c.is_whitespace() && !"·•:：，,。.!！?？~～…".contains(c))
        .collect()
}

impl Policy {
    pub(super) fn new(settings: Settings) -> Self {
        #[derive(Deserialize)]
        struct Labels {
            dialogue_choice_blacklist: Vec<String>,
        }
        let mut blocked = if settings.skip_npc_menu {
            let labels: Labels = serde_json::from_str(include_str!(
                "../../../../../../../../src/maapetit/agent/daily/labels.json"
            ))
            .expect("embedded dialogue labels");
            labels.dialogue_choice_blacklist
        } else {
            Vec::new()
        };
        blocked.extend(
            settings
                .blacklist
                .split(|c: char| c.is_whitespace() || ",，、;；".contains(c))
                .map(clean)
                .filter(|s| !s.is_empty()),
        );
        Self {
            mode: settings.mode,
            blocked,
        }
    }

    fn allows(&self, count: usize) -> bool {
        match self.mode {
            Mode::First => count > 0,
            Mode::Single => count == 1,
            Mode::Pause => false,
        }
    }

    fn safe<'a>(&self, text: impl Iterator<Item = &'a str>) -> bool {
        let joined: String = text.map(clean).collect();
        !joined.is_empty() && !self.blocked.iter().any(|kw| joined.contains(kw))
    }
}

fn settled(a: &[Bounds], b: &[Bounds]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.x.abs_diff(b.x) <= 4
                && a.y.abs_diff(b.y) <= 4
                && a.width.abs_diff(b.width) <= 4
                && a.height.abs_diff(b.height) <= 4
        })
}

fn roi(boxes: &[Bounds]) -> [usize; 4] {
    // All pills are in the search rectangle inset at least 40 px from every edge.
    let (mut l, mut t, mut r, mut b) = (1280, 720, 0, 0);
    for p in boxes {
        l = l.min(p.x);
        t = t.min(p.y);
        r = r.max(p.x + p.width);
        b = b.max(p.y + p.height);
    }
    [l - 6, t - 6, r - l + 12, b - t + 12]
}

#[derive(Default)]
pub(super) struct Selection {
    boxes: Vec<Bounds>,
    blocked: Option<Menu>,
    clicked: Option<(Menu, Instant)>,
}

impl Selection {
    pub(super) fn candidate(
        &mut self,
        policy: &Policy,
        frame: &Frame<'_>,
        boxes: &[Bounds],
    ) -> Option<Menu> {
        let stable = settled(&self.boxes, boxes);
        self.boxes.clear();
        self.boxes.extend_from_slice(boxes);
        if !stable {
            self.blocked = None;
            return None;
        }
        if !policy.allows(boxes.len()) {
            return None;
        }
        let rect = roi(boxes);
        let sig = signature::menu(frame.bgr().as_chunks::<3>().0, rect);
        if self.clicked.as_ref().is_some_and(|(last, t)| {
            t.elapsed() < Duration::from_millis(480) && !signature::changed(last, &sig)
        }) || self
            .blocked
            .as_ref()
            .is_some_and(|last| !signature::changed(last, &sig))
        {
            return None;
        }
        if !policy.blocked.is_empty() {
            let hits = frame.ocr(rect.map(|v| v as i32))?;
            if hits.is_empty() {
                return None;
            }
            if !policy.safe(hits.iter().map(|h| h.text.as_str())) {
                self.blocked = Some(sig);
                return None;
            }
        }
        Some(sig)
    }

    pub(super) fn confirm(
        &self,
        frame: &Frame<'_>,
        boxes: &[Bounds],
        sig: &Menu,
    ) -> Option<(i32, i32)> {
        let first = boxes.first()?;
        if !settled(&self.boxes, boxes)
            || signature::changed(
                sig,
                &signature::menu(frame.bgr().as_chunks::<3>().0, roi(boxes)),
            )
        {
            return None;
        }
        Some((
            (first.x + first.width / 2) as i32,
            (first.y + first.height / 2) as i32,
        ))
    }

    pub(super) fn clicked(&mut self, sig: Menu) {
        self.clicked = Some((sig, Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protect_the_whole_menu_including_later_options() {
        let p = Policy::new(Settings {
            mode: Mode::First,
            skip_npc_menu: true,
            blacklist: "星际、冒险 测试".into(),
        });
        assert!(p.allows(2));
        assert!(!p.safe(["确定", "送 禮！"].into_iter()));
        assert!(!p.safe(["确定", "去冒险"].into_iter()));
        assert!(p.safe(["继续剧情"].into_iter()));
        assert!(!p.safe([":？"].into_iter()));
        let p = Policy::new(Settings {
            mode: Mode::Single,
            skip_npc_menu: false,
            blacklist: "".into(),
        });
        assert!(p.allows(1) && !p.allows(2));
        assert!(p.safe(["送礼"].into_iter()));
        assert!(!Policy {
            mode: Mode::Pause,
            ..p
        }
        .allows(1));
    }

    #[test]
    fn wait_for_staggered_pills() {
        let a = Bounds {
            x: 900,
            y: 100,
            width: 160,
            height: 40,
        };
        let b = Bounds { y: 200, ..a };
        assert!(!settled(&[a], &[a, b]));
        assert!(!settled(&[a, b], &[a, Bounds { x: 905, ..b }]));
        assert!(settled(&[a, b], &[a, Bounds { x: 903, ..b }]));
    }
}
