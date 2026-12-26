use super::super::{center, colors, open_phone, zh, Command, Point, Result, Roi, Screen, Ui, DOCK};
use maapetit_account::RedeemOutcome;

const SETTINGS: Roi = [40, 15, 200, 85];
const ACCOUNT: Roi = [485, 10, 315, 75];
const GO: Roi = [960, 180, 240, 90];
const TITLE: Roi = [480, 185, 320, 60];
const INPUT: [usize; 4] = [445, 298, 820, 350];
const SUBMIT: Roi = [520, 410, 240, 85];
const DIALOG: Roi = [410, 180, 460, 350];
const BODY: Roi = [410, 250, 460, 150];
const ERROR: Roi = [450, 248, 380, 62];
const CONFIRM: Roi = [520, 420, 240, 85];

fn modal(frame: &impl Screen) -> Result<bool> {
    Ok(frame
        .masked_read(INPUT, TITLE)?
        .iter()
        .any(|h| zh::normalize(&h.text).contains("输入兑换码")))
}

fn wait(ui: &impl Ui) -> Result {
    ui.perform(Command::Wait, 250)
}

pub(super) fn navigate(ui: &impl Ui) -> Result {
    let first = ui.capture()?;
    if modal(&first)? || first.find(GO, &["前往兑换"])?.is_some() {
        return Ok(());
    }
    if !first.contains(SETTINGS, &["设置"])? {
        open_phone(ui)?;
        for attempt in 0..=20 {
            if let Some(gear) = ui.capture()?.locate("ui/phone_settings.png", DOCK, 0.74) {
                ui.click(gear, 900)?;
                break;
            }
            if attempt == 20 {
                return Err("未识别到手机设置按钮");
            }
            wait(ui)?;
        }
    }
    for attempt in 0..=16 {
        let frame = ui.capture()?;
        if frame.find(GO, &["前往兑换"])?.is_some() {
            return Ok(());
        }
        if frame.contains(SETTINGS, &["设置"])? {
            if let Some(point) = frame.locate("ui/settings_account.png", ACCOUNT, 0.72) {
                ui.click(point, 750)?;
                break;
            }
        }
        if attempt == 16 {
            return Err("未能确认设置中的账号标签");
        }
        wait(ui)?;
    }
    for _ in 0..14 {
        if ui.capture()?.find(GO, &["前往兑换"])?.is_some() {
            return Ok(());
        }
        wait(ui)?;
    }
    Err("未在设置的账号页找到前往兑换")
}

fn open(ui: &impl Ui) -> Result {
    let frame = ui.capture()?;
    if modal(&frame)? {
        // Clear the previous contents before typing on an existing dialog.
        ui.click((737, 319), 250)?;
    } else {
        let go = frame.find(GO, &["前往兑换"])?.ok_or("未确认前往兑换按钮")?;
        ui.click(go, 650)?;
    }
    for _ in 0..14 {
        if modal(&ui.capture()?)? {
            return Ok(());
        }
        wait(ui)?;
    }
    Err("未确认兑换码输入框")
}

fn button(frame: &impl Screen, area: Roi, label: &str) -> Result<Option<Point>> {
    Ok(frame
        .masked_read(INPUT, area)?
        .into_iter()
        .find(|h| zh::normalize(h.text.trim()) == label)
        .map(|h| center(h.rect)))
}

fn inline_error(frame: &impl Screen) -> bool {
    colors(frame, ERROR)
        .filter(|&[h, s, v]| !(16..165).contains(&h) && s >= 100 && v >= 140)
        .nth(299)
        .is_some()
}

pub(super) fn submit<U: Ui>(
    ui: &U,
    code: &str,
    mut verify: impl FnMut(&[u8], &str) -> bool,
) -> Result {
    open(ui)?;
    ui.click((580, 322), 250)?;
    if !modal(&ui.capture()?)? {
        return Err("输入框已关闭，未发送兑换码");
    }
    for ch in code.bytes() {
        ui.perform(Command::Character(ch), 25)?;
    }
    ui.perform(Command::Wait, 350)?;
    for _ in 0..30 {
        let frame = ui.capture()?;
        if !modal(&frame)? {
            return Err("兑换码界面已变化，未提交");
        }
        // The previous response can outlive the clear button. Never attribute
        // it to a new submission, even when the cooldown has already expired.
        if inline_error(&frame) {
            wait(ui)?;
            continue;
        }
        if let Some(point) = button(&frame, SUBMIT, "兑换")? {
            if !verify(frame.pixels(), code) {
                return Err("未能核对输入内容，未提交兑换码");
            }
            return ui.click(point, 600);
        }
        wait(ui)?;
    }
    Err("兑换冷却尚未结束或未确认兑换按钮")
}

fn classify(text: &str) -> Option<RedeemOutcome> {
    let normalized = zh::normalize(text);
    let has = |words: &[&str]| words.iter().any(|w| normalized.contains(w));
    if has(&[
        "未开启",
        "尚未",
        "暂未",
        "未成功",
        "不成功",
        "网络",
        "服务器",
        "连接",
        "超时",
        "繁忙",
        "重试",
        "稍后",
        "稍候",
        "维护",
        "频繁",
        "冷却",
        "系统错误",
        "系统异常",
    ]) {
        return None;
    }
    if has(&[
        "兑换成功",
        "已被使用",
        "已使用",
        "已兑换",
        "已领取",
        "重复兑换",
    ]) {
        return Some(RedeemOutcome::Redeemed);
    }
    if has(&[
        "已被领完",
        "已领完",
        "已用完",
        "过期",
        "失效",
        "不存在",
        "上限",
        "兑换码错误",
        "格式错误",
        "输入错误",
        "有误",
        "不匹配",
        "无效",
    ]) {
        return Some(RedeemOutcome::Invalid);
    }
    None
}

pub(super) fn outcome(ui: &impl Ui) -> Result<(RedeemOutcome, Option<Point>)> {
    for _ in 0..18 {
        let frame = ui.capture()?;
        let title = frame.masked_read(INPUT, DIALOG)?;
        if title
            .iter()
            .any(|h| zh::normalize(&h.text).contains("兑换提示"))
        {
            let confirm = button(&frame, CONFIRM, "确认")?.ok_or("未确认兑换结果按钮")?;
            let text = frame
                .read(BODY)?
                .iter()
                .map(|h| h.text.trim())
                .collect::<String>();
            return classify(&text)
                .map(|v| (v, Some(confirm)))
                .ok_or("兑换结果待核对，保留兑换码以便重试");
        }
        if inline_error(&frame) && modal(&frame)? {
            let text = frame
                .masked_read(INPUT, ERROR)?
                .iter()
                .map(|h| h.text.trim())
                .collect::<String>();
            if let Some(value) = classify(&text) {
                return Ok((value, None));
            }
        }
        wait(ui)?;
    }
    Err("未识别到明确的兑换结果，保留兑换码以便重试")
}

pub(super) fn leave(ui: &impl Ui) -> Result {
    if modal(&ui.capture()?)? {
        ui.click((859, 212), 500)?;
    }
    if modal(&ui.capture()?)? {
        return Err("未能关闭兑换弹窗");
    }
    super::super::finish(ui)
}

#[test]
fn transient_failures_do_not_consume_codes() {
    for text in [
        "兑换功能尚未开启",
        "网络错误，请稍后再试",
        "兑换未成功",
        "服务器繁忙",
        "确认",
    ] {
        assert_eq!(classify(text), None);
    }
    for text in ["兑换成功，奖励已发送至邮箱", "该兑换码已被使用", "已兌換"]
    {
        assert_eq!(classify(text), Some(RedeemOutcome::Redeemed));
    }
    for text in ["兑换码已过期", "兑换码不存在"] {
        assert_eq!(classify(text), Some(RedeemOutcome::Invalid));
    }
}
