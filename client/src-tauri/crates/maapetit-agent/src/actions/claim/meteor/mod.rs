//! Template matches may select a slot, never authorize opening it.
mod item;
#[cfg(test)]
mod tests;
use super::{changed, Command, Result, Screen, Ui, ESC};
use item::{button, check_prompt, Kind, Options, GRID, OPEN, POSTCARD};

const BAG_LOST: &str = "未确认背包消耗品界面，已停止";

fn consumables(frame: &impl Screen) -> Result<bool> {
    Ok(button(frame, [840, 0, 270, 82], "消耗品")?.is_some())
}

fn enter(ui: &impl Ui) -> Result {
    let mut opened = false;
    let mut switched = false;
    for _ in 0..8 {
        let frame = ui.capture()?;
        check_prompt(&frame)?;
        if consumables(&frame)? {
            return Ok(());
        }
        if !switched
            && (frame.contains(
                [840, 625, 360, 95],
                &["默认顺序", "按品质", "按数量", "按获取", "排序"],
            )? || frame.contains([0, 620, 280, 100], &["便携餐食包"])?)
        {
            ui.click((1222, 216), 650)?;
            switched = true;
        } else if !opened && !switched && frame.phone()? {
            ui.perform(Command::Key(ESC), 650)?;
        } else if !opened && !switched && frame.hud()? {
            ui.perform(Command::Action("backpack"), 850)?;
            opened = true;
        } else {
            ui.perform(Command::Wait, 250)?;
        }
    }
    Err(BAG_LOST)
}

fn ready(frame: &impl Screen) -> Result {
    check_prompt(frame)?;
    if !consumables(frame)? {
        return Err(BAG_LOST);
    }
    if button(frame, POSTCARD, "领取")?.is_some()
        || button(frame, OPEN, "打开")?.is_some()
        || frame.reward_popup()?
    {
        return Err("请先关闭物品详情或奖励弹窗");
    }
    Ok(())
}

fn scroll(ui: &impl Ui, before: &impl Screen, down: bool) -> Result<bool> {
    let (start, end) = if down { (540, 220) } else { (220, 540) };
    ui.perform(Command::Swipe((1030, start), (1030, end)), 650)?;
    let after = ui.capture()?;
    ready(&after)?;
    Ok(changed(before, &after, GRID))
}

fn open(ui: &impl Ui, kind: Kind, slot: super::Point) -> Result {
    ui.click(slot, 550)?;
    let detail = ui.capture()?;
    check_prompt(&detail)?;
    if !consumables(&detail)?
        || button(&detail, POSTCARD, "领取")?.is_some()
        || detail.reward_popup()?
    {
        return Err(BAG_LOST);
    }
    let action = kind.verify(&detail)?;
    // The item may have been consumed even if no postcard appears.
    // Never retry either button after an ambiguous transition.
    ui.click(action, 450)?;
    for _ in 0..20 {
        let frame = ui.capture()?;
        check_prompt(&frame)?;
        if let Some(claim) = button(&frame, POSTCARD, "领取")? {
            if button(&frame, OPEN, "打开")?.is_some() {
                return Err("物品详情仍然可见，无法确认明信片");
            }
            ui.click(claim, 550)?;
            return return_to_bag(ui);
        }
        ui.perform(Command::Wait, 250)?;
    }
    Err("点击打开后未确认明信片，已停止且未重复打开")
}

fn return_to_bag(ui: &impl Ui) -> Result {
    let mut dismissed = false;
    for _ in 0..13 {
        let frame = ui.capture()?;
        check_prompt(&frame)?;
        if frame.reward_popup()? {
            if !dismissed {
                ui.click((640, 675), 550)?;
                dismissed = true;
                continue;
            }
        } else if button(&frame, POSTCARD, "领取")?.is_none()
            && consumables(&frame)?
            && button(&frame, OPEN, "打开")?.is_none()
        {
            return Ok(());
        }
        ui.perform(Command::Wait, 250)?;
    }
    Err("领取后未确认返回背包，已停止")
}

#[derive(Default)]
pub(super) struct Count {
    pub(super) flying: u32,
    pub(super) drifting: u32,
}

pub(super) fn claim(ui: &impl Ui, param: &str, count: &mut Count) -> Result {
    let options = Options::parse(param)?;
    enter(ui)?;
    for _ in 0..6 {
        let frame = ui.capture()?;
        ready(&frame)?;
        if !scroll(ui, &frame, false)? {
            break;
        }
    }
    let mut pages = 0;
    let mut stalled = false;
    while count.flying + count.drifting < options.limit() {
        let frame = ui.capture()?;
        ready(&frame)?;
        if let Some((kind, slot)) = options.candidate(&frame) {
            open(ui, kind, slot)?;
            match kind {
                Kind::Flying => count.flying += 1,
                Kind::Drifting => count.drifting += 1,
            }
            stalled = false;
        } else {
            if pages >= 30 {
                return Err("已达背包翻页上限，未确认全部扫描完成");
            }
            pages += 1;
            let moved = scroll(ui, &frame, true)?;
            if stalled && !moved {
                break;
            }
            stalled = !moved;
        }
    }

    ready(&ui.capture()?)?;
    ui.click((1222, 30), 650)?;
    for _ in 0..6 {
        let frame = ui.capture()?;
        if !consumables(&frame)? && frame.hud()? {
            return Ok(());
        }
        ui.perform(Command::Wait, 250)?;
    }
    Err("关闭背包后未确认返回主界面")
}
