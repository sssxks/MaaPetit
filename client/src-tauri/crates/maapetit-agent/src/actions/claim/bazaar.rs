//! Daily social rewards are collected in the bazaar, reached through 艾莎莎尼.
use super::{back, finish, Command, Page, Result, Screen, Ui};
mod travel;

const GUIDE: Page = Page {
    header: [20, 15, 420, 260],
    titles: &["街市导览", "每日交游"],
};
const HUD: Page = Page {
    header: [1040, 0, 220, 105],
    titles: &["街市导览"],
};

pub(super) fn claim(ui: &impl Ui) -> Result {
    let frame = ui.capture()?;
    if !GUIDE.visible(&frame)? {
        if frame.phone()? {
            finish(ui)?;
        }
        if !HUD.visible(&ui.capture()?)? {
            travel::arrive(ui)?;
        }
        if !HUD.visible(&ui.capture()?)? {
            return Err("未能到达星空街市，请在街市内重试");
        }
        ui.perform(Command::Key(116), 900)?; // F5
        if !GUIDE.wait(ui, 14)? {
            return Err("未能打开街市导览");
        }
    }
    let page = ui.capture()?;
    if !page.contains([170, 130, 260, 100], &["每日交游"])? {
        let tab = page
            .find([20, 120, 300, 185], &["每日交游"])?
            .unwrap_or((145, 215));
        ui.click(tab, 600)?;
    }
    for _ in 0..8 {
        let page = ui.capture()?;
        if !page.contains([20, 120, 410, 180], &["每日交游"])? {
            return Err("未检测到每日交游页面");
        }
        let Some(button) = page.find([160, 320, 960, 330], &["领取"])? else {
            back(ui, &page)?;
            return if HUD.wait(ui, 10)? {
                Ok(())
            } else {
                Err("未能返回星空街市")
            };
        };
        ui.click(button, 800)?;
        GUIDE.dismiss(ui)?;
    }
    Err("每日交游仍有未领取的奖励")
}
