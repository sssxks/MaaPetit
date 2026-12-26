use super::{finish, open_phone, Page, Result, Screen, Ui, DOCK};
use serde::Deserialize;

const MAIL: Page = Page {
    header: [20, 15, 480, 120],
    titles: &["飞件箱", "日常飞件", "系统飞件", "パフポスト"],
};

#[derive(Default, Deserialize)]
struct Options {
    #[serde(default)]
    delete_read_mail: bool,
}

pub(super) fn claim(ui: &impl Ui, param: &str) -> Result {
    let options = if param.is_empty() {
        Options::default()
    } else {
        serde_json::from_str(param).map_err(|_| "无法读取飞件箱选项")?
    };
    if !MAIL.visible(&ui.capture()?)? {
        open_phone(ui)?;
        let phone = ui.capture()?;
        if !phone.phone()? {
            return Err("手机界面已关闭");
        }
        let icon = phone
            .locate("ui/phone_mail.png", DOCK, 0.74)
            .unwrap_or((368, 615));
        ui.click(icon, 900)?;
        if !MAIL.wait(ui, 16)? {
            return Err("未检测到飞件箱界面");
        }
    }

    for (labels, fallback) in [
        (["日常飞件", "日常"], (145, 92)),
        (["系统飞件", "システム"], (335, 92)),
    ] {
        let page = ui.capture()?;
        if !MAIL.visible(&page)? {
            return Err("飞件箱已关闭");
        }
        let tab = page.find([20, 55, 470, 75], &labels)?.unwrap_or(fallback);
        ui.click(tab, 600)?;
        let page = ui.capture()?;
        if !MAIL.visible(&page)? {
            return Err("未能切换飞件分类");
        }
        let button = page
            .find(
                [210, 620, 240, 80],
                &[
                    "领取全部",
                    "一键领取",
                    "全部领取",
                    "一括受取",
                    "すべて受け取る",
                    "全て受け取る",
                ],
            )?
            .unwrap_or((326, 661));
        ui.click(button, 800)?;
        MAIL.dismiss(ui)?;
        if options.delete_read_mail {
            delete_read(ui)?;
        }
    }
    finish(ui)
}

fn delete_read(ui: &impl Ui) -> Result {
    let frame = ui.capture()?;
    if !MAIL.visible(&frame)? {
        return Err("飞件箱已关闭");
    }
    // Never use coordinate fallbacks for deletion or confirmation.
    let Some(delete) = frame.find([20, 620, 220, 80], &["删除已读", "既読削除", "既読を削除"])?
    else {
        return Ok(());
    };
    ui.click(delete, 600)?;
    let dialog = ui.capture()?;
    if let Some(confirm) = dialog.find([380, 320, 520, 260], &["确认", "确定", "決定", "はい"])?
    {
        let body = [340, 180, 600, 245];
        if !dialog.contains(body, &["删除", "削除"])?
            || !dialog.contains(body, &["已读", "既読"])?
        {
            return Err("未确认删除已读飞件，已停止");
        }
        ui.click(confirm, 500)?;
    } else if !MAIL.visible(&dialog)? {
        return Err("无法识别删除已读飞件对话框");
    }
    Ok(())
}
