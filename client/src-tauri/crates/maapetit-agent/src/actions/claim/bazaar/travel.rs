use super::super::{changed, colors, markers::beacon, zh, Command, Point, Result, Roi, Screen, Ui};
use super::HUD;
use std::time::{Duration, Instant};

const NPC: &[&str] = &["艾莎莎尼", "エササーニ"];
const TABS: Roi = [50, 500, 440, 88];
const PORTRAITS: Roi = [30, 570, 1020, 125];
const CARD: Roi = [960, 260, 310, 240];
const TRACK: Roi = [960, 475, 310, 115];
const SPEAKER: Roi = [330, 488, 250, 52];
const CHOICES: Roi = [800, 230, 440, 290];
const INTERACT: Roi = [830, 340, 50, 180];
const NOT_ARRIVED: &str = "未能到达星空街市，请靠近艾莎莎尼或在街市内重试";

pub(super) fn arrive(ui: &impl Ui) -> Result {
    let current = ui.capture()?;
    if current.contains(SPEAKER, NPC)? {
        return talk(ui);
    }
    if !near(&current)? {
        if !tracking(&current)? {
            start_tracking(ui)?;
        }
        walk(ui)?;
    }
    ui.perform(Command::Action("interact"), 950)?;
    talk(ui)
}

fn near(frame: &impl Screen) -> Result<bool> {
    let Some((x, y)) = frame.locate("exploration/interact_f.png", INTERACT, 0.84) else {
        return Ok(false);
    };
    frame.contains([x + 7, y - 24, 250, 48], NPC)
}

fn tracking(frame: &impl Screen) -> Result<bool> {
    let text = frame
        .read([15, 130, 280, 130])?
        .into_iter()
        .map(|hit| zh::normalize(&hit.text))
        .collect::<String>();
    Ok(text.contains("正在寻找") && NPC.iter().any(|name| text.contains(name)))
}

fn neighbors(frame: &impl Screen) -> Result<Option<Point>> {
    frame.find(TABS, &["友邻", "Neighbors", "ご近所さん"])
}

fn start_tracking(ui: &impl Ui) -> Result {
    let current = ui.capture()?;
    if neighbors(&current)?.is_none() {
        if !current.hud()? {
            return Err(NOT_ARRIVED);
        }
        ui.perform(Command::Action("map"), 900)?;
    }
    let tab = neighbors(&ui.capture()?)?.ok_or("未找到地图友邻页签，请在星空街市内重试")?;
    ui.click(tab, 650)?;
    for page in 0..5 {
        let frame = ui.capture()?;
        if neighbors(&frame)?.is_none() {
            return Err("地图已关闭，请在星空街市内重试");
        }
        if let Some(point) = frame.locate("nav/npc_aisashani.png", PORTRAITS, 0.8) {
            ui.click(point, 600)?;
            let card = ui.capture()?;
            if card.find(CARD, NPC)?.is_some() {
                if !card.contains(TRACK, &["取消寻找", "取消追踪", "キャンセル"])? {
                    let start = card
                        .find(TRACK, &["寻找友邻", "寻找", "追踪", "探しにいく"])?
                        .ok_or("未找到友邻追踪按钮，请在星空街市内重试")?;
                    ui.click(start, 900)?;
                }
                if neighbors(&ui.capture()?)?.is_some() {
                    ui.perform(Command::Action("map"), 650)?;
                }
                return Ok(());
            }
        }
        if page == 4 {
            break;
        }
        ui.perform(Command::Swipe((880, 628), (180, 628)), 550)?;
        if !changed(&frame, &ui.capture()?, [30, 600, 1020, 56]) {
            break;
        }
    }
    if neighbors(&ui.capture()?)?.is_some() {
        ui.perform(Command::Action("map"), 650)?;
    }
    Err("未能在地图定位艾莎莎尼，请在星空街市内重试")
}

// Move in short, interruptible segments. A fresh marker is required before
// each step, and the interaction prompt must identify the intended resident.
fn walk(ui: &impl Ui) -> Result {
    let started = Instant::now();
    let mut lost = 0;
    let mut stalls = 0;
    let mut last_walk = None;
    let mut previous_error = 0;
    for _ in 0..180 {
        if started.elapsed() > Duration::from_secs(70) {
            break;
        }
        let frame = ui.capture()?;
        if near(&frame)? {
            return Ok(());
        }
        let Some((x, y)) = beacon(&frame) else {
            lost += 1;
            if lost > 8 {
                break;
            }
            ui.perform(Command::Wait, 200)?;
            continue;
        };
        lost = 0;
        let error = x - 640;
        if y > 555 || error.abs() > 95 {
            let dx = if y > 555 {
                if error >= 0 {
                    300
                } else {
                    -300
                }
            } else {
                error.signum() * (error.abs() * 48 / 100).clamp(75, 360)
            };
            ui.perform(Command::Turn(dx, 0), 130)?;
            previous_error = error;
            last_walk = None;
            continue;
        }
        if last_walk
            .as_ref()
            .is_some_and(|last| !changed(last, &frame, [140, 260, 1000, 380]))
        {
            stalls += 1;
            if stalls >= 3 {
                break;
            }
        } else {
            stalls = 0;
        }
        if error.abs() > 34 {
            let gain = if previous_error * error < 0 { 20 } else { 34 };
            ui.perform(Command::Turn(error * gain / 100, 0), 100)?;
        }
        if stalls == 2 {
            let water = |x| {
                colors(&frame, [x, 440, 510, 255])
                    .filter(|&[h, s, v]| (94..=114).contains(&h) && s >= 145 && v >= 95)
                    .count()
            };
            let (left, right) = (water(20), water(750));
            if left.abs_diff(right) < 5200 {
                break;
            }
            ui.perform(
                Command::Hold(if left > right { b'D' } else { b'A' }, 380),
                100,
            )?;
        } else {
            ui.perform(Command::Hold(b'W', 400), 90)?;
        }
        last_walk = Some(frame);
        previous_error = error;
    }
    Err(NOT_ARRIVED)
}

fn talk(ui: &impl Ui) -> Result {
    let mut selected = false;
    for _ in 0..16 {
        let frame = ui.capture()?;
        if HUD.visible(&frame)? {
            return Ok(());
        }
        if frame.contains(SPEAKER, NPC)? {
            let choices = frame.read(CHOICES)?;
            if !selected {
                let choice = choices.iter().find(|hit| {
                    let label = zh::normalize(&hit.text);
                    label.starts_with("去星空街市") || label.trim() == "星空街市"
                });
                if let Some(hit) = choice {
                    ui.click(super::super::center(hit.rect), 950)?;
                    selected = true;
                    continue;
                }
            }
            if !choices.is_empty() {
                return Err("未确认街市传送选项，请在星空街市内重试");
            }
            ui.perform(Command::Action("skip"), 700)?;
        } else if selected {
            if HUD.wait(ui, 88)? {
                return Ok(());
            }
            break;
        } else if near(&frame)? {
            ui.perform(Command::Action("interact"), 900)?;
        } else {
            ui.perform(Command::Wait, 500)?;
        }
    }
    Err(NOT_ARRIVED)
}
