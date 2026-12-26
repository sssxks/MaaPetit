use super::{colors, zh};
use super::{finish, open_phone, Command, Page, Point, Result, Roi, Screen, TextHit, Ui, APPS};
use std::collections::HashSet;

const EVENTS: Page = Page {
    header: [30, 15, 240, 85],
    titles: &["活动中心", "イベントセンター"],
};
const PILLS: Roi = [25, 130, 250, 460];
const CONTENT: Roi = [280, 100, 980, 600];

pub(super) fn claim(ui: &impl Ui) -> Result {
    open(ui)?;
    let mut visited = HashSet::new();
    for category in 0..2 {
        if category == 1 {
            if !EVENTS.visible(&ui.capture()?)? {
                return Err("活动中心已关闭");
            }
            ui.click((152, 108), 650)?;
        }
        let page = ui.capture()?;
        if !EVENTS.visible(&page)? {
            return Err("未能切换活动分类");
        }
        let mut rows = page.read(PILLS)?;
        rows.sort_unstable_by_key(|hit| hit.rect.y);
        let mut previous: Option<i32> = None;
        for hit in rows {
            let label = hit.text.trim();
            if label.chars().count() < 2
                || previous.is_some_and(|y| hit.rect.y - y < 24)
                || !visited.insert(label.to_owned())
            {
                continue;
            }
            previous = Some(hit.rect.y);
            let normalized = zh::normalize(label);
            let tea = normalized.contains("七盏茶");
            if !tea
                && !["七日", "成长礼", "成長ギフト", "ログインボーナス", "签到"]
                    .iter()
                    .any(|s| label.contains(s) || normalized.contains(s))
                && !red_dot(&page, &hit)
            {
                continue;
            }
            // A prior reward or animation may have shifted the list. Locate the row again.
            let current = ui.capture()?;
            if !EVENTS.visible(&current)? {
                return Err("活动中心已关闭");
            }
            let Some(row) = current.find(PILLS, &[label])? else {
                continue;
            };
            ui.click(row, 750)?;
            if tea {
                check_in(ui)?;
            }
            collect(ui)?;
        }
    }
    finish(ui)
}

fn open(ui: &impl Ui) -> Result {
    let frame = ui.capture()?;
    if EVENTS.visible(&frame)? {
        return Ok(());
    }
    if frame.hud()? {
        ui.perform(Command::Key(113), 1000)?; // F2
        if EVENTS.wait(ui, 10)? {
            return Ok(());
        }
    }
    open_phone(ui)?;
    let icon = ui
        .capture()?
        .find(APPS, &["活动中心", "イベント", "イベントセンター"])?
        .ok_or("未找到活动中心图标")?;
    ui.click(icon, 1000)?;
    if EVENTS.wait(ui, 18)? {
        Ok(())
    } else {
        Err("未能进入活动中心")
    }
}

fn collect(ui: &impl Ui) -> Result {
    // Match the whole label. Purchase and exchange buttons also contain reward verbs.
    const LABELS: &[&str] = &[
        "一键领取",
        "全部领取",
        "领取全部",
        "领取奖励",
        "领奖",
        "签到",
        "领取",
        "一括受取",
        "すべて受け取る",
        "全て受け取る",
        "受け取る",
        "報酬受取",
        "報酬を受け取る",
    ];
    for _ in 0..6 {
        let frame = ui.capture()?;
        if !EVENTS.visible(&frame)? {
            return Err("活动中心已关闭");
        }
        let Some(target) = frame.find(CONTENT, LABELS)? else {
            break;
        };
        ui.click(target, 800)?;
        EVENTS.dismiss(ui)?;
    }
    Ok(())
}

fn check_in(ui: &impl Ui) -> Result {
    const CARDS: [Point; 7] = [
        (826, 488),
        (945, 488),
        (1064, 488),
        (826, 628),
        (945, 628),
        (1064, 628),
        (1182, 558),
    ];
    let frame = ui.capture()?;
    if !EVENTS.visible(&frame)? {
        return Err("活动中心已关闭");
    }
    for (x, y) in CARDS {
        // Claimed cards have a darker olive patch (HSV S >= 65, V <= 205).
        let olive = colors(&frame, [x - 35, y - 42, 70, 30])
            .filter(|&[_, s, v]| s >= 65 && v <= 205)
            .take(945)
            .count();
        if olive < 945 {
            // 45% of the 70 × 30 patch
            ui.click((x, y), 750)?;
            return EVENTS.dismiss(ui);
        }
    }
    Ok(())
}

fn red_dot(frame: &impl Screen, hit: &TextHit) -> bool {
    let rect = hit.rect;
    let roi = [
        (rect.x - 25).max(0),
        (rect.y - 22).max(0),
        (rect.width + 75).min(250),
        (rect.height + 36).min(70),
    ];
    colors(frame, roi)
        .filter(|&[h, s, v]| (h <= 15 || h >= 165) && s >= 145 && v >= 165)
        .take(24)
        .count()
        == 24
}
