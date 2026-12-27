//! Enter the book at a fishing break. Do not open the phone or send
//! Escape to an unrecognized screen during recovery.
use super::{badges, collect, Collected, Command, Point, Result, Roi, Screen, Ui, BOOK};
use crate::actions::{claim::center, zh};

#[derive(Debug, PartialEq, Eq)]
pub(in crate::actions) enum Visit {
    NoBadge,
    OpenFailed,
    Returned(Collected),
}

fn entry(frame: &impl Screen, roi: Roi) -> Result<Option<Point>> {
    const LABELS: &[&str] = &[
        "络米足迹",
        "足迹",
        "足跡",
        "Footprints",
        "Loomi",
        "ルミートレイル",
    ];
    const OTHER: &[&str] = &[
        "街市导览",
        "导览",
        "活动中心",
        "活动",
        "星海唤舟",
        "星湾",
        "星球建设",
        "背包",
    ];
    for hit in frame.read(roi)? {
        let label = zh::normalize(&hit.text);
        if LABELS.iter().any(|s| label.contains(s)) && !OTHER.iter().any(|s| label.contains(s)) {
            let (x, y) = center(hit.rect);
            return Ok(Some((x.clamp(20, 1260), y.clamp(20, 700))));
        }
    }
    Ok(None)
}

fn gift(frame: &impl Screen) -> Result<Option<Point>> {
    for (x, y) in badges(frame, [880, 0, 400, 44], 0.68) {
        let left = x - 60;
        let width = (1280 - left).min(76);
        if entry(frame, [left, y + 24, width, 44])?.is_some() {
            return Ok(Some(((x - 24).clamp(20, 1260), y + 22)));
        }
    }
    Ok(None)
}

pub(in crate::actions) fn check(ui: &impl Ui, frame: &impl Screen, daily: bool) -> Result<Visit> {
    let icon = gift(frame)?;
    if icon.is_none() && !daily {
        return Ok(Visit::NoBadge);
    }
    ui.perform(Command::Key(b'L'), 900)?;
    let mut opened = BOOK.wait(ui, 8)?;
    if !opened {
        // The original coordinates can be stale if L opened a different page.
        let latest = ui.capture()?;
        if latest.hud()? {
            let target = if icon.is_some() {
                gift(&latest)?
            } else {
                entry(&latest, [900, 0, 380, 100])?
            };
            if let Some(target) = target {
                ui.click(target, 1000)?;
                opened = BOOK.wait(ui, 10)?;
            }
        }
    }
    let result = if opened {
        collect(ui).map(Visit::Returned)
    } else {
        Ok(Visit::OpenFailed)
    };
    close(ui)?;
    result
}

fn close(ui: &impl Ui) -> Result {
    let mut escaped = false;
    let mut closed = false;
    let mut streak = 0;
    for _ in 0..9 {
        let page = ui.capture()?;
        if page.reward_popup()? {
            streak = 0;
            ui.click((640, 675), 550)?;
            continue;
        }
        if !BOOK.visible(&page)? {
            streak = 0;
            if page.hud()? {
                return Ok(());
            }
        } else if !escaped {
            escaped = true;
            ui.perform(Command::Key(27), 650)?;
            continue;
        } else if !closed {
            streak += 1;
            if streak >= 2 {
                closed = true;
                ui.click((1222, 40), 700)?;
                continue;
            }
        }
        ui.perform(Command::Wait, 200)?;
    }
    Err("未能确认足迹手册已关闭，已停止钓鱼。")
}
