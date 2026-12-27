//! A shared Esc prompt is meaningful only after the matching workbench was visible.
use super::super::{input::Session, key::Binding, vision::Frame};
use super::{
    jump::color,
    template::{Pixels, Template},
};
use maa_framework::common::Rect;
use std::{
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bench {
    Cooking,
    Crafting,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Skip,
    CloseReward,
    Continue(i32, i32),
}

#[derive(Clone, Copy)]
struct Sequence {
    bench: Bench,
    until: Instant,
    closing: bool,
    attempts: u8,
}

impl Sequence {
    fn menu(bench: Bench, now: Instant) -> Self {
        let seconds = match bench {
            Bench::Cooking => 8,
            Bench::Crafting => 10,
        };
        Self {
            bench,
            until: now + Duration::from_secs(seconds),
            closing: false,
            attempts: 0,
        }
    }

    fn acted(&mut self, action: Action, now: Instant) {
        if !self.closing {
            self.until = now
                + Duration::from_secs(match action {
                    Action::Skip if self.bench == Bench::Cooking => 10,
                    Action::Skip => 8,
                    _ => 4,
                });
        }
        if action != Action::Skip {
            self.closing = true;
        }
        self.attempts += 1;
    }
}

struct Skip {
    esc: Template,
    arrow: Template,
}

impl Skip {
    fn load(root: &Path) -> Option<Self> {
        Some(Self {
            esc: Template::load(&root.join("cook_skip_esc.png"))?,
            arrow: Template::load(&root.join("cook_skip_icon.png"))?,
        })
    }

    fn visible(&self, pixels: &Pixels) -> bool {
        // Compare top-left offsets of the 38x20 keycap and 22x21 skip icon.
        let Some((x, y)) = self.esc.center(pixels, [1080, 10, 125, 75], 0.80, 0.78) else {
            return false;
        };
        let left = (x - 19 + 70) as usize;
        let top = (y - 10 - 5).max(10) as usize;
        let right = (left + 52 + 22).min(1275);
        let bottom = (y as usize - 10 + 5 + 21).min(85);
        self.arrow
            .center(pixels, [left, top, right - left, bottom - top], 0.64, 0.76)
            .is_some()
    }
}

fn dark_button(bgr: &[u8], rect: Rect) -> bool {
    let mut dark = 0;
    let mut light = 0;
    let mut sum = 0.;
    let mut squares = 0.;
    let count = f64::from(rect.width * rect.height);
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            let i = ((y * 1280 + x) * 3) as usize;
            let [b, g, r] = [bgr[i], bgr[i + 1], bgr[i + 2]];
            let gray = 0.114 * f64::from(b) + 0.587 * f64::from(g) + 0.299 * f64::from(r);
            dark += i32::from(b <= 115 && g <= 115 && r <= 120);
            light += i32::from(gray >= 150.);
            sum += gray;
            squares += gray * gray;
        }
    }
    f64::from(dark) >= 0.40 * count
        && f64::from(light) >= 0.04 * count
        && squares * count - sum * sum >= (18. * count).powi(2)
}

#[derive(Clone, Copy)]
enum Cue {
    CraftTitle,
    Cook,
    Explore,
}
const COOK_BUTTONS: [(&str, Cue); 3] = [
    ("cooking/cook_start_btn.png", Cue::Cook),
    ("cooking/cook_start_btn_hq.png", Cue::Cook),
    ("cooking/cook_explore_btn.png", Cue::Explore),
];

fn matches_color(bgr: &[u8], rect: Rect, cue: Cue) -> bool {
    let mut matches = 0;
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            let [h, s, v] = color(bgr, x as usize, y as usize);
            let hit = match cue {
                Cue::Cook => (15..=32).contains(&h) && s >= 75 && v >= 190,
                Cue::Explore => (80..=105).contains(&h) && s >= 80 && v >= 120,
                Cue::CraftTitle => (14..=34).contains(&h) && s >= 90 && v >= 170,
            };
            matches += i32::from(hit);
        }
    }
    matches * 100
        >= (if matches!(cue, Cue::CraftTitle) {
            40
        } else {
            45
        }) * rect.width
            * rect.height
}

fn complete(frame: &Frame<'_>, bench: Bench) -> Option<Action> {
    match bench {
        Bench::Cooking => {
            frame.find_template("cooking/cook_reward_title.png", [520, 130, 240, 85], 0.76)?;
            frame.find_template(
                "cooking/cook_reward_continue.png",
                [530, 620, 220, 80],
                0.76,
            )?;
            Some(Action::CloseReward)
        }
        Bench::Crafting => {
            let title =
                frame.find_template("exploration/craft_done_title.png", [90, 70, 240, 95], 0.76)?;
            if !matches_color(frame.bgr(), title, Cue::CraftTitle) {
                return None;
            }
            let btn = frame.find_template(
                "exploration/craft_continue_btn.png",
                [680, 595, 240, 90],
                0.76,
            )?;
            dark_button(frame.bgr(), btn).then_some(Action::Continue(
                btn.x + btn.width / 2,
                btn.y + btn.height / 2,
            ))
        }
    }
}

pub(super) struct Workshop {
    cooking: bool,
    crafting: bool,
    skip: Skip,
    sequence: Option<Sequence>,
    next: Instant,
}

impl Workshop {
    pub(super) fn new(cooking: bool, crafting: bool) -> Option<Self> {
        Some(Self {
            cooking,
            crafting,
            skip: Skip::load(Path::new("resource/image/cooking"))?,
            sequence: None,
            next: Instant::now(),
        })
    }

    pub(super) fn reset(&mut self) {
        self.sequence = None;
    }

    fn menu(&self, frame: &Frame<'_>) -> Option<Bench> {
        if self.crafting
            && frame
                .find_template(
                    "exploration/craft_confirm_btn.png",
                    [940, 620, 260, 90],
                    0.76,
                )
                .is_some_and(|rect| dark_button(frame.bgr(), rect))
        {
            return Some(Bench::Crafting);
        }
        if self.cooking
            && COOK_BUTTONS.into_iter().any(|(name, cue)| {
                frame
                    .find_template(name, [1030, 632, 230, 72], 0.76)
                    .is_some_and(|rect| matches_color(frame.bgr(), rect, cue))
            })
        {
            return Some(Bench::Cooking);
        }
        None
    }

    pub(super) fn tick(
        &mut self,
        session: &Session<'_>,
        frame: &Frame<'_>,
    ) -> Result<bool, &'static str> {
        let now = Instant::now();
        if now < self.next {
            return Ok(self.sequence.is_some());
        }
        self.next = now + Duration::from_millis(200);
        if frame
            .find_template(
                "fishing/tool_tab.png",
                petit_hud::TOOL_TAB_ROI.map(|v| v as i32),
                petit_hud::TOOL_TAB_CC_THRESHOLD,
            )
            .is_some()
        {
            self.reset();
            return Ok(false);
        }
        if let Some(menu) = self.menu(frame) {
            self.sequence = Some(Sequence::menu(menu, now));
            self.next = now + Duration::from_millis(100);
            return Ok(true);
        }
        let Some(mut seq) = self
            .sequence
            .take()
            .filter(|s| now < s.until && s.attempts < 4)
        else {
            return Ok(false);
        };
        // Never send blind Esc pulses or confirm use of high-quality ingredients.
        if seq.bench == Bench::Cooking
            && frame
                .find_template("cooking/cook_hq_title.png", [410, 118, 460, 62], 0.72)
                .is_some()
        {
            self.sequence = Some(Sequence::menu(seq.bench, now));
            return Ok(true);
        }
        let decision = complete(frame, seq.bench).or_else(|| {
            (!seq.closing && self.skip.visible(frame.bgr().as_chunks::<3>().0))
                .then_some(Action::Skip)
        });
        let Some(action) = decision else {
            if !seq.closing {
                self.sequence = Some(seq);
            }
            self.next = now + Duration::from_millis(80);
            return Ok(false);
        };
        let sent = match action {
            Action::Skip | Action::CloseReward => session.press(Binding::Key(27), Duration::ZERO),
            Action::Continue(x, y) => {
                let fresh = session.capture().ok_or("制作结果截图失败")?;
                if (fresh.width(), fresh.height()) != (1280, 720)
                    || complete(&fresh, seq.bench) != Some(action)
                {
                    return Ok(true);
                }
                session.click(x, y)
            }
        };
        if !sent {
            return Err("辅助制作或烹饪输入失败");
        }
        let sent_at = Instant::now();
        seq.acted(action, sent_at);
        self.next = sent_at + Duration::from_millis(if action == Action::Skip { 180 } else { 400 });
        self.sequence = Some(seq);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets() -> &'static Path {
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../resource/image"
        ))
    }

    fn stamp(bgr: &mut [u8], name: &str, x: i32, y: i32) -> Rect {
        let img = image::open(assets().join(name)).unwrap().into_rgba8();
        for (dx, dy, pixel) in img.enumerate_pixels() {
            if pixel[3] == 0 {
                continue;
            }
            let i = 3 * ((y as usize + dy as usize) * 1280 + x as usize + dx as usize);
            bgr[i..i + 3].copy_from_slice(&[pixel[2], pixel[1], pixel[0]]);
        }
        Rect {
            x,
            y,
            width: img.width() as i32,
            height: img.height() as i32,
        }
    }

    #[test]
    fn workbench_menu_and_result_color_checks_on_packaged_assets() {
        let mut frame = vec![0; 1280 * 720 * 3];
        for name in [
            "exploration/craft_confirm_btn.png",
            "exploration/craft_continue_btn.png",
        ] {
            let rect = stamp(&mut frame, name, 950, 620);
            assert!(dark_button(&frame, rect));
            frame.fill(40);
            assert!(!dark_button(&frame, rect));
        }
        let title = stamp(&mut frame, "exploration/craft_done_title.png", 100, 80);
        assert!(matches_color(&frame, title, Cue::CraftTitle));
        for (name, cue) in COOK_BUTTONS {
            let rect = stamp(&mut frame, name, 1050, 638);
            assert!(matches_color(&frame, rect, cue), "{name}");
        }
    }

    #[test]
    fn skip_needs_the_arrow_on_the_same_row_as_escape() {
        let mut frame = vec![40; 1280 * 720 * 3];
        let detector = Skip::load(&assets().join("cooking")).unwrap();
        stamp(&mut frame, "cooking/cook_skip_esc.png", 1110, 30);
        stamp(&mut frame, "cooking/cook_skip_icon.png", 1200, 52);
        assert!(!detector.visible(frame.as_chunks::<3>().0));
        stamp(&mut frame, "cooking/cook_skip_icon.png", 1200, 33);
        assert!(detector.visible(frame.as_chunks::<3>().0));
    }

    #[test]
    fn closing_retries_never_extend_the_deadline() {
        let start = Instant::now();
        let mut cooking = Sequence::menu(Bench::Cooking, start);
        cooking.acted(Action::Skip, start + Duration::from_secs(6));
        assert_eq!(cooking.until, start + Duration::from_secs(16));
        cooking.acted(Action::CloseReward, start + Duration::from_secs(8));
        cooking.acted(Action::CloseReward, start + Duration::from_secs(9));
        assert_eq!(cooking.until, start + Duration::from_secs(12));
        assert!(cooking.closing);
    }
}
