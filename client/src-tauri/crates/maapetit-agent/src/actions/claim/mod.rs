//! Foreground reward tasks, calibrated for the 1280 × 720 game view.
mod bazaar;
mod encyclopedia;
mod events;
mod footprints;
#[cfg(windows)]
pub(super) use footprints::{check as check_footprints, Visit as FootprintVisit};
#[cfg(windows)]
pub(super) mod local_ocr;
mod mail;
mod markers;
mod meteor;
#[cfg(windows)]
pub(super) mod redeem;
#[cfg(test)]
mod replay;
mod resident;
pub(super) use resident::Resident;
#[cfg(windows)]
pub(super) mod visit;
#[cfg(windows)]
pub(super) use visit::run as star_visit;

use maa_framework::{common::Rect, context::Context, custom::ActionArgs};
use std::time::Duration;

use super::{
    input::{self, Session},
    key::{self, Binding},
    message,
    vision::{Frame, TextHit},
    zh,
};

pub(super) type Roi = [i32; 4];
pub(super) type Point = (i32, i32);
pub(super) type Result<T = ()> = std::result::Result<T, &'static str>;

const DOCK: Roi = [100, 570, 390, 90];
const APPS: Roi = [90, 140, 410, 440];
const ESC: u8 = 27;

pub(super) fn center(rect: Rect) -> Point {
    (rect.x + rect.width / 2, rect.y + rect.height / 2)
}

pub(super) fn colors(frame: &impl Screen, [x, y, w, h]: Roi) -> impl Iterator<Item = [u8; 3]> + '_ {
    frame
        .pixels()
        .as_chunks::<{ 1280 * 3 }>()
        .0
        .iter()
        .skip(y as usize)
        .take(h as usize)
        .flat_map(move |row| {
            row.as_chunks::<3>()
                .0
                .iter()
                .skip(x as usize)
                .take(w as usize)
        })
        .map(|&[b, g, r]| super::template::hsv(r.into(), g.into(), b.into()))
}

pub(super) trait Screen {
    fn read(&self, roi: Roi) -> Result<Vec<TextHit>>;
    #[cfg(windows)]
    fn masked_read(&self, bounds: [usize; 4], roi: Roi) -> Result<Vec<TextHit>>;
    fn locate(&self, name: &str, roi: Roi, threshold: f64) -> Option<Point>;
    fn pixels(&self) -> &[u8];

    fn find(&self, roi: Roi, labels: &[&str]) -> Result<Option<Point>> {
        Ok(self
            .read(roi)?
            .iter()
            .find(|hit| {
                let text = hit.text.trim();
                labels.contains(&text) || labels.contains(&zh::normalize(text).as_str())
            })
            .map(|hit| center(hit.rect)))
    }

    fn contains(&self, roi: Roi, labels: &[&str]) -> Result<bool> {
        Ok(self.read(roi)?.iter().any(|hit| {
            let normalized = zh::normalize(&hit.text);
            labels
                .iter()
                .any(|label| hit.text.contains(label) || normalized.contains(label))
        }))
    }

    fn reward_popup(&self) -> Result<bool> {
        Ok(self.reward_prompt()? || self.reward_title()?)
    }

    fn reward_prompt(&self) -> Result<bool> {
        self.contains(
            [420, 560, 440, 150],
            &[
                "点击屏幕继续",
                "点击空白处继续",
                "点击任意位置继续",
                "点击继续",
                "點擊螢幕繼續",
                "點擊空白處繼續",
                "點擊繼續",
                "画面をタップして続行",
                "画面をクリックして続行",
                "空白部分をクリック",
            ],
        )
    }

    fn reward_title(&self) -> Result<bool> {
        self.contains(
            [480, 110, 320, 95],
            &[
                "获得物品",
                "恭喜获得",
                "獲得物品",
                "恭喜獲得",
                "獲得アイテム",
                "アイテム獲得",
            ],
        )
    }

    fn hud(&self) -> Result<bool> {
        Ok(self
            .locate("fishing/tool_tab.png", [1175, 570, 90, 60], 0.75)
            .is_some()
            || self.contains(
                [950, 0, 330, 120],
                &[
                    "星湾",
                    "星灣",
                    "络米足迹",
                    "絡米足跡",
                    "背包",
                    "街市导览",
                    "街市導覽",
                    "バッグ",
                    "惑星建設",
                    "ルミートレイル",
                ],
            )?)
    }

    fn phone(&self) -> Result<bool> {
        Ok(["ui/phone_mail.png", "ui/phone_settings.png"]
            .iter()
            .any(|name| self.locate(name, DOCK, 0.78).is_some())
            || self
                .find(
                    APPS,
                    &[
                        "奇物商城",
                        "星海唤舟",
                        "星海喚舟",
                        "络米足迹",
                        "絡米足跡",
                        "万象收藏",
                        "萬象收藏",
                        "星订单",
                        "星訂單",
                        "小栖地",
                        "キュリオモール",
                        "ルミートレイル",
                        "万象フォリオ",
                    ],
                )?
                .is_some())
    }
}

impl Screen for Frame<'_> {
    #[cfg(windows)]
    fn masked_read(&self, bounds: [usize; 4], roi: Roi) -> Result<Vec<TextHit>> {
        self.masked(bounds).ok_or("无法遮挡输入内容")?.read(roi)
    }
    fn read(&self, roi: Roi) -> Result<Vec<TextHit>> {
        self.ocr(roi).ok_or("文字识别失败")
    }
    fn locate(&self, name: &str, roi: Roi, threshold: f64) -> Option<Point> {
        self.find_template(name, roi, threshold).map(center)
    }
    fn pixels(&self) -> &[u8] {
        self.bgr()
    }
}

#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub(super) enum Command {
    Click(Point),
    #[cfg(windows)]
    Character(u8),
    #[cfg(windows)]
    AltClick(Point),
    Swipe(Point, Point),
    Action(&'static str),
    Hold(u8, u64),
    Turn(i32, i32),
    Key(u8),
    Wait,
}

pub(super) trait Ui {
    type Screen<'a>: Screen
    where
        Self: 'a;
    fn capture(&self) -> Result<Self::Screen<'_>>;
    fn perform(&self, command: Command, delay_ms: u64) -> Result;

    fn click(&self, target: Point, delay_ms: u64) -> Result {
        self.perform(Command::Click(target), delay_ms)
    }
}

impl Ui for Session<'_> {
    type Screen<'a>
        = Frame<'a>
    where
        Self: 'a;
    fn capture(&self) -> Result<Self::Screen<'_>> {
        let frame = Session::capture(self).ok_or("无法截图或已停止任务")?;
        if (frame.width(), frame.height()) != (1280, 720) {
            return Err("请使用 16:9 游戏画面");
        }
        Ok(frame)
    }
    fn perform(&self, command: Command, delay_ms: u64) -> Result {
        let sent = match command {
            Command::Click((x, y)) => self.click(x, y),
            #[cfg(windows)]
            Command::Character(ch) => self.input_character(ch),
            #[cfg(windows)]
            Command::AltClick((x, y)) => self.alt_click(x, y),
            Command::Action(name) => {
                let key = key::resolve(self.context, name).ok_or("无法读取游戏按键")?;
                self.press(key, Duration::ZERO)
            }
            Command::Hold(key, ms) => self.press(Binding::Key(key), Duration::from_millis(ms)),
            Command::Turn(x, y) => self.turn(x, y),
            Command::Swipe(from, to) => self.swipe(from, to, Duration::from_millis(160)),
            Command::Key(key) => self.press(Binding::Key(key), Duration::ZERO),
            Command::Wait => true,
        };
        if sent && self.wait(Duration::from_millis(delay_ms)) {
            Ok(())
        } else {
            Err("任务已停止或游戏不在前台")
        }
    }
}

struct Page {
    header: Roi,
    titles: &'static [&'static str],
}

fn changed(a: &impl Screen, b: &impl Screen, [x, y, w, h]: Roi) -> bool {
    let (a, b) = (a.pixels(), b.pixels());
    if a.len() != b.len() {
        return true;
    }
    let mut total = 0u32;
    let threshold = (w * h * 3 * 5 / 2) as u32;
    for row in y..y + h {
        let start = ((row * 1280 + x) * 3) as usize;
        let end = start + w as usize * 3;
        let (Some(old), Some(new)) = (a.get(start..end), b.get(start..end)) else {
            return false;
        };
        total += old
            .iter()
            .zip(new)
            .map(|(l, r)| u32::from(l.abs_diff(*r)))
            .sum::<u32>();
        if total > threshold {
            return true;
        }
    }
    false
}

impl Page {
    fn visible(&self, frame: &impl Screen) -> Result<bool> {
        frame.contains(self.header, self.titles)
    }

    fn wait(&self, ui: &impl Ui, attempts: usize) -> Result<bool> {
        for _ in 0..attempts {
            if self.visible(&ui.capture()?)? {
                return Ok(true);
            }
            ui.perform(Command::Wait, 250)?;
        }
        Ok(false)
    }

    // The previous page sometimes remains legible behind the reward modal.
    fn dismiss(&self, ui: &impl Ui) -> Result {
        for _ in 0..4 {
            let frame = ui.capture()?;
            if frame.reward_popup()? {
                ui.click((640, 675), 550)?;
            } else if self.visible(&frame)? {
                return Ok(());
            } else {
                ui.perform(Command::Wait, 250)?;
            }
        }
        if self.visible(&ui.capture()?)? {
            Ok(())
        } else {
            Err("领取后未返回任务界面")
        }
    }
}

fn back(ui: &impl Ui, frame: &impl Screen) -> Result {
    match frame.locate("ui/close_x.png", [1150, 0, 130, 100], 0.78) {
        Some(point) => ui.click(point, 650),
        None => ui.perform(Command::Key(ESC), 650),
    }
}

fn open_phone(ui: &impl Ui) -> Result {
    for _ in 0..4 {
        let frame = ui.capture()?;
        if frame.phone()? {
            return Ok(());
        }
        if !frame.hud()? {
            back(ui, &frame)?;
            continue;
        }
        ui.perform(Command::Action("phone"), 800)?;
        // A blank frame during the phone animation must not trigger another Esc.
        for _ in 0..12 {
            ui.perform(Command::Wait, 250)?;
            let frame = ui.capture()?;
            if frame.phone()? {
                return Ok(());
            }
            if frame.hud()? {
                break;
            }
        }
    }
    Err("未能打开手机界面")
}

fn finish(ui: &impl Ui) -> Result {
    for _ in 0..4 {
        let frame = ui.capture()?;
        if frame.hud()? {
            return Ok(());
        }
        back(ui, &frame)?;
    }
    if ui.capture()?.hud()? {
        Ok(())
    } else {
        Err("未能返回游戏主界面")
    }
}

fn run(
    context: &Context,
    args: &ActionArgs<'_>,
    name: &str,
    action: impl FnOnce(&Session<'_>) -> Result,
) -> bool {
    let mut result = Err("任务已停止");
    let ok = input::run(context, |session| {
        result = action(session);
        result.is_ok()
    });
    let text = match result {
        Ok(()) if ok => "已完成",
        Ok(()) => "任务已停止",
        Err(error) => error,
    };
    let message = format!("【{name}】{text}");
    if result.is_err() {
        message::notify(context, args.node_name, &message);
    } else {
        message::write(args.node_name, &message);
    }
    ok
}

pub(super) fn mail(context: &Context, args: &ActionArgs<'_>) -> bool {
    run(context, args, "领取飞件箱", |ui| {
        mail::claim(ui, args.param)
    })
}

pub(super) fn open_meteors(context: &Context, args: &ActionArgs<'_>) -> bool {
    run(context, args, "自动打开流星", |ui| {
        let mut count = meteor::Count::default();
        let result = meteor::claim(ui, args.param, &mut count);
        message::write(
            args.node_name,
            &format!(
                "【自动打开流星】已确认领取飞流星 {} 个，漂流星 {} 个",
                count.flying, count.drifting
            ),
        );
        result
    })
}

pub(super) fn bazaar(context: &Context, args: &ActionArgs<'_>) -> bool {
    run(context, args, "星空街市每日交游", |ui| {
        bazaar::claim(ui)
    })
}

pub(super) fn footprints(context: &Context, args: &ActionArgs<'_>) -> bool {
    run(context, args, "领取足迹手册", |ui| {
        footprints::claim(ui)
    })
}

pub(super) fn events(context: &Context, args: &ActionArgs<'_>) -> bool {
    run(context, args, "活动中心签到与领奖", |ui| {
        events::claim(ui)
    })
}

pub(super) fn encyclopedia(context: &Context, args: &ActionArgs<'_>) -> bool {
    run(context, args, "领取万象收藏", |ui| {
        encyclopedia::claim(ui)
    })
}
