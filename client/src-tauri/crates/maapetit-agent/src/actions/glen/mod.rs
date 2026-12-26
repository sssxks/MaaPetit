//! Select eligible fish at Glenn's Goods and stop for manual review.
mod detail;
pub(super) mod food;
mod grid;
mod plan;
#[cfg(test)]
mod replay;
mod workflow;

use super::{
    claim::local_ocr::Reader,
    color_template::{Pixels, Template},
    input::{self, Session},
    message,
    vision::{Frame, TextHit},
};
use chrono::Utc;
use detail::Screen;
use grid::{Region, Slot};
use maa_framework::{context::Context, custom::ActionArgs};
use maapetit_account::{build_fishing_stats_readonly_in_root, read_multi_account_stats};
use plan::{Config, Plan};
use serde_json::Value;
use std::{cell::RefCell, path::Path, time::Duration};
use workflow::{Control, Result, Ui};

struct Shop<'a> {
    stream: RefCell<Option<food::Frames>>,
    session: &'a Session<'a>,
    reader: RefCell<Reader>,
    node: &'a str,
}
struct View<'a> {
    frame: Frame<'a>,
    reader: &'a RefCell<Reader>,
}

fn read_hits(mut hits: Vec<TextHit>, region: Region) -> String {
    hits.sort_unstable_by_key(|hit| (hit.rect.y, hit.rect.x));
    let minimum = if region[2] <= 40 { 0.5 } else { 0.25 };
    hits.iter()
        .filter(|hit| hit.score >= minimum)
        .map(|hit| hit.text.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

fn selected_count(screen: &impl Screen, slot: Slot, reader: &mut Reader) -> Option<u32> {
    let slider = detail::slider(screen.pixels(), reader)?;
    // Exclude the orange minus button. OCR can read it as a trailing zero.
    let badge = screen
        .text([slot.x - 24, slot.y - 36, 26, 26])
        .and_then(|s| detail::number(&s));
    badge.is_none_or(|n| n == slider).then_some(slider)
}

impl Screen for View<'_> {
    fn pixels(&self) -> &Pixels {
        self.frame.bgr().as_chunks::<3>().0
    }
    fn text(&self, region: Region) -> Option<String> {
        Some(read_hits(self.frame.ocr(region.map(|v| v as i32))?, region))
    }
    fn counter(&self, slot: Slot) -> Option<u32> {
        selected_count(self, slot, &mut self.reader.borrow_mut())
    }
}

const INTERRUPTED: &str = "任务已停止或游戏失焦。";
impl Ui for Shop<'_> {
    type Frame<'a>
        = View<'a>
    where
        Self: 'a;
    fn capture(&self) -> Result<View<'_>> {
        let frame = match self.stream_frame(true)? {
            Some(frame) => frame,
            None => self
                .controller_frame()?
                .masked_uid()
                .ok_or("未能遮挡账号信息。")?,
        };
        Ok(View {
            frame,
            reader: &self.reader,
        })
    }
    fn perform(&self, control: Control) -> Result {
        let (x, y, delay) = match control {
            Control::Creatures => (1232, 323, 550),
            Control::Inspect(s) => (s.x, s.y, 350),
            Control::Cancel(s) => (s.x + 15, s.y - 22, 280),
            Control::Increase => (845, 455, 250),
            Control::Decrease => (623, 455, 250),
            Control::Minimum => (658, 480, 280),
            Control::Scroll => {
                return (self
                    .session
                    .swipe((1035, 540), (1035, 240), Duration::from_millis(450))
                    && self.session.wait(Duration::from_millis(450)))
                .then_some(())
                .ok_or(INTERRUPTED);
            }
        };
        // Restrict all clicks to controls above the entire checkout strip.
        if !(600..1280).contains(&x) || !(20..625).contains(&y) {
            return Err("已拦截超出安全操作范围的点击。");
        }
        (self.session.click(x as i32, y as i32) && self.session.wait(Duration::from_millis(delay)))
            .then_some(())
            .ok_or(INTERRUPTED)
    }
    fn log(&self, text: &str) {
        message::write(self.node, text);
    }
}

impl Shop<'_> {
    fn capture_game(&self) -> Result<Frame<'_>> {
        if self.session.stopping() {
            return Err(INTERRUPTED);
        }
        match self.stream_frame(false)? {
            Some(frame) => Ok(frame),
            None => self.controller_frame(),
        }
    }
    fn controller_frame(&self) -> Result<Frame<'_>> {
        let frame = self.session.capture().ok_or(INTERRUPTED)?;
        if (frame.width(), frame.height()) != (1280, 720) {
            return Err("格连自动勾选仅支持 16:9 画面。");
        }
        Ok(frame)
    }
    fn account(&self, root: &Path) -> Result<String> {
        if read_multi_account_stats(root).map_err(|_| "无法读取钓鱼统计设置。")? {
            for i in 0..3 {
                if i != 0 && !self.session.wait(Duration::from_millis(250)) {
                    return Err(INTERRUPTED);
                }
                if let Some(key) = self.reader.borrow_mut().account(self.capture_game()?.bgr()) {
                    return Ok(key);
                }
            }
            message::notify(
                self.session.context,
                self.node,
                "未识别到账号，将读取默认钓鱼记录，请在出售前手动核对。",
            );
        }
        Ok("default".into())
    }
    fn plan(&self, config: Config) -> Result<Plan> {
        if !config.requires_ledger() {
            return Ok(Plan::new(config, &Value::Null));
        }
        let root = crate::data_dir();
        let key = self.account(&root)?;
        let stats =
            build_fishing_stats_readonly_in_root(&root, &key).map_err(|_| "无法读取钓鱼记录。")?;
        let day =
            maapetit_account::catch_day(&root, Utc::now()).map_err(|_| "无法获取服务器日期。")?;
        Ok(Plan::new(config, &stats["stats"]["days"][&day]))
    }
}

fn select(session: &Session<'_>, args: &ActionArgs<'_>) -> Result<String> {
    let config = serde_json::from_str::<Config>(args.param).map_err(|_| "格连勾选参数无效。")?;
    let shop = Shop {
        stream: RefCell::default(),
        session,
        node: args.node_name,
        reader: RefCell::new(Reader::load().ok_or("无法加载本地识别模型。")?),
    };
    let warning = Template::load(Path::new("resource/image/glenn_sell_undonated_warn.png"))
        .ok_or("未找到未捐赠标记模板。")?;
    let mut plan = shop.plan(config)?;
    let pending = plan.pending();
    workflow::select(&shop, &warning, &mut plan)?;
    if !pending {
        return Ok("今日暂无可勾选的普通钓获记录。".into());
    }
    Ok(format!(
        "格连新增勾选 {} 格、共 {} 条。未自动出售，请手动核对。",
        plan.slots, plan.total
    ))
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    input::run(context, |session| match select(session, args) {
        Ok(text) => {
            message::notify(context, args.node_name, &text);
            true
        }
        Err(error) => {
            message::notify(
                context,
                args.node_name,
                &format!("格连勾选已停止。{error}请手动核对勾选。"),
            );
            false
        }
    })
}
