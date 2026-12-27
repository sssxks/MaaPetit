#[cfg(windows)]
mod fishing;
#[cfg(windows)]
pub(in crate::actions) use fishing::{check, Visit};

use super::{
    changed, colors, finish, markers::badges, open_phone, Command, Page, Point, Result, Roi,
    Screen, Ui, APPS,
};

const BOOK: Page = Page {
    header: [30, 15, 260, 75],
    titles: &[
        "足迹手册",
        "络米足迹",
        "常驻",
        "常設",
        "ルミートレイル",
        "トレイル手帳",
    ],
};
const TABS: Roi = [25, 10, 425, 68];
pub(super) const CARDS: Roi = [140, 100, 1030, 610];
pub(super) const CARD_LABELS: &[&str] = &["领取", "受け取る", "受取"];
pub(super) const DAILY_REWARD: Roi = [860, 400, 400, 240];

pub(super) fn orbit_target((x, y): Point) -> Point {
    ((x - 44).max(860), (y + 36).min(680))
}

pub(super) fn claim(ui: &impl Ui) -> Result {
    open(ui)?;
    collect(ui)?;
    finish(ui)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::actions) struct Collected {
    pub permanent: u32,
    pub daily: u32,
}

fn collect(ui: &impl Ui) -> Result<Collected> {
    let frame = ui.capture()?;
    if frame.contains([20, 175, 920, 115], &["每日足迹行为", "今日已走过星球"])? {
        if let Some(tab) = frame.find(TABS, &["常驻", "常設", "恒常"])? {
            ui.click(tab, 700)?;
        }
    }
    Ok(Collected {
        permanent: permanent(ui)?,
        daily: daily(ui)?,
    })
}

fn open(ui: &impl Ui) -> Result {
    let frame = ui.capture()?;
    if BOOK.visible(&frame)? {
        return Ok(());
    }
    if frame.hud()? {
        ui.perform(Command::Key(b'L'), 900)?;
        if BOOK.wait(ui, 8)? {
            return Ok(());
        }
        if let Some(icon) = ui
            .capture()?
            .find([900, 0, 380, 100], &["络米足迹", "ルミートレイル"])?
        {
            ui.click(icon, 1000)?;
            if BOOK.wait(ui, 10)? {
                return Ok(());
            }
        }
    }
    open_phone(ui)?;
    let icon = ui
        .capture()?
        .find(APPS, &["络米足迹", "ルミートレイル"])?
        .ok_or("在手机上未找到足迹手册")?;
    ui.click(icon, 1000)?;
    if !BOOK.wait(ui, 16)? {
        return Err("未能进入足迹手册");
    }
    Ok(())
}

fn jump(frame: &impl Screen, roi: Roi) -> bool {
    colors(frame, roi)
        .filter(|&[h, s, v]| (3..=16).contains(&h) && s >= 150 && v >= 180)
        .take(220)
        .count()
        == 220
}

fn permanent(ui: &impl Ui) -> Result<u32> {
    let mut count = 0;
    let mut tried = Vec::<Point>::new();
    let mut jumps = 0;
    let mut scrolls = 0;
    let mut previous = None;
    let mut scrolled = false;
    for _ in 0..40 {
        let page = ui.capture()?;
        if !BOOK.visible(&page)? {
            return Err("足迹手册已关闭");
        }
        if let Some(reward) = page.find(CARDS, CARD_LABELS)? {
            ui.click(reward, 750)?;
            BOOK.dismiss(ui)?;
            count += 1;
            tried.clear();
        } else {
            let up = jump(&page, [1135, 145, 115, 105]);
            let down = jump(&page, [1135, 590, 115, 115]);
            let moved = previous
                .as_ref()
                .is_none_or(|last| changed(last, &page, CARDS));
            if (up || down) && jumps < 5 && (moved || scrolled) {
                let target = if up && (scrolled || !down) {
                    (1191, 191)
                } else {
                    (1191, 650)
                };
                ui.click(target, 750)?;
                jumps += 1;
                scrolled = false;
                previous = Some(page);
                continue;
            }
            let mut side = badges(&page, [40, 68, 105, 632], 0.78);
            if side.is_empty() && !up && !down {
                return Ok(count);
            }
            if scrolls < 5 && (!scrolled || moved) {
                ui.perform(Command::Swipe((640, 540), (640, 240)), 500)?;
                scrolls += 1;
                scrolled = true;
                previous = Some(page);
                continue;
            }
            side.sort_by_key(|&(x, y)| (x < 102, y));
            let Some((x, y)) = side.into_iter().find(|&(x, y)| {
                tried
                    .iter()
                    .all(|&(a, b)| (a - x).abs() > 16 || (b - y).abs() > 16)
            }) else {
                return Ok(count);
            };
            tried.push((x, y));
            ui.click(((x - 32).max(30), (y + 20).min(690)), 750)?;
        }
        jumps = 0;
        scrolls = 0;
        previous = None;
        scrolled = false;
    }
    Err("足迹卡片未能处理完，请检查画面")
}

fn daily(ui: &impl Ui) -> Result<u32> {
    let mut count = 0;
    let page = ui.capture()?;
    let Some(tab) = page.find(TABS, &["每日", "デイリー", "毎日"])? else {
        return Ok(count);
    };
    if !page.contains([20, 175, 920, 115], &["每日足迹行为", "今日已走过星球"])? {
        ui.click(tab, 750)?;
    }
    let mut stalled = 0;
    for round in 0..15 {
        let mut last = None;
        let mut quiet = 0;
        let attempts = if round == 0 { 14 } else { 7 };
        let mut found = false;
        for _ in 0..attempts {
            let frame = ui.capture()?;
            let badges = badges(&frame, DAILY_REWARD, 0.78);
            if let Some(&(x, y)) = badges.first() {
                if !BOOK.visible(&frame)? {
                    return Err("每日足迹已关闭");
                }
                ui.click(orbit_target((x, y)), 800)?;
                BOOK.dismiss(ui)?;
                let after = ui.capture()?;
                if changed(&frame, &after, DAILY_REWARD) {
                    count += 1;
                    stalled = 0;
                } else {
                    stalled += 1;
                    if stalled >= 2 {
                        return Err("每日奖励气泡未响应");
                    }
                }
                found = true;
                break;
            }
            // Orbit rewards appear after the distance animation has settled.
            if last
                .as_ref()
                .is_some_and(|old| !changed(old, &frame, [40, 180, 1180, 460]))
                && super::markers::badges(&frame, [260, 0, 220, 68], 0.78).is_empty()
            {
                quiet += 1;
                if quiet >= 2 {
                    return Ok(count);
                }
            } else {
                quiet = 0;
            }
            last = Some(frame);
            ui.perform(Command::Wait, 350)?;
        }
        if !found {
            break;
        }
    }
    Ok(count)
}
