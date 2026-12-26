//! Star codes stay local to this process, including the OCR verification step.
mod panel;
mod status;
pub(in crate::actions) use {
    panel::home_point,
    status::{skip, Kind},
};
#[cfg(test)]
mod tests;

use super::{
    center, input, local_ocr::Reader, message, ActionArgs, Command, Context, Point, Result, Roi,
    Screen, Ui,
};
use image::GrayImage;
use panel::Panel;
use unicode_normalization::UnicodeNormalization;

const REDACT: [usize; 4] = [365, 280, 930, 406];
const PANEL_MOVED: &str = "星空码输入面板发生变化，已停止";
const MISMATCH: &str = "无法核对星空码和区服，已取消拜访";

trait LineReader {
    fn read(&mut self, line: &GrayImage) -> Option<String>;
}
impl LineReader for Reader {
    fn read(&mut self, line: &GrayImage) -> Option<String> {
        self.line(line)
    }
}

// Avoid Debug and Display implementations for private input.
pub(in crate::actions) struct Code {
    region: Option<String>,
    body: [u8; 8],
}

impl Code {
    pub(in crate::actions) fn parse(value: &str) -> Option<Self> {
        let normalized = value.nfkc().collect::<String>();
        let value = normalized.trim().to_ascii_uppercase();
        let (region, raw) = match value.split_once('-') {
            Some((prefix @ ("ASIA" | "USA" | "EUR" | "THM"), code)) => {
                (Some(format!("{prefix}-")), code)
            }
            Some(_) => return None,
            None => (None, value.as_str()),
        };
        let body: [u8; 8] = raw.as_bytes().try_into().ok()?;
        if !body.iter().all(u8::is_ascii_alphanumeric) || !body.iter().any(u8::is_ascii_alphabetic)
        {
            return None;
        }
        Some(Self { region, body })
    }
}

pub(in crate::actions) fn notify(context: &Context, node: &str, kind: Kind, text: &str) {
    message::write(node, text);
    let focus = serde_json::json!({
        "MaaPetit_Daily_Message":{"focus":{"Node.Action.Starting":{"kind":kind,"content":text}}}
    });
    let _ = context.run_task("MaaPetit_Daily_Message", &focus.to_string());
}

pub(in crate::actions) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    #[derive(serde::Deserialize)]
    struct Params {
        star_code: String,
    }
    let report = |kind, text: &str| notify(context, args.node_name, kind, text);
    let Some(code) = serde_json::from_str::<Params>(args.param)
        .ok()
        .and_then(|p| Code::parse(&p.star_code))
    else {
        report(
            status::Kind::Failure,
            "请填写有效的星空码，国际服请保留区服前缀",
        );
        return false;
    };
    let Some(mut reader) = Reader::load() else {
        report(status::Kind::Failure, "本地文字识别不可用，已取消拜访");
        return false;
    };
    input::run(context, |session| {
        let result = submit(session, &code, &mut reader, &report, 0);
        if let Err(reason) = result {
            if !session.stopping() {
                report(status::Kind::Failure, reason);
            }
        }
        result.is_ok()
    })
}

pub(in crate::actions) fn visit(ui: &impl Ui, code: &Code, report: impl Fn(Kind, &str)) -> Result {
    let mut reader = Reader::load().ok_or("本地文字识别不可用，已取消拜访")?;
    submit(ui, code, &mut reader, &report, 3)
}

fn open(ui: &impl Ui, reader: &mut impl LineReader, mut menu_attempts: u8) -> Result<Panel> {
    #[derive(PartialEq)]
    enum Stage {
        Hud,
        Multiplayer,
        Code,
        Use,
    }
    let mut stage = Stage::Hud;
    for _ in 0..13 {
        let frame = ui.capture()?;
        if let Some(panel) = Panel::detect(&frame, reader) {
            return Ok(panel);
        }
        if stage != Stage::Use {
            if let Some(tab) = panel::use_tab(&frame, reader) {
                ui.click(tab, 550)?;
                stage = Stage::Use;
                continue;
            }
        }
        if matches!(stage, Stage::Hud | Stage::Multiplayer) {
            let menu = frame.masked_read(REDACT, [0, 400, 490, 320])?;
            let mut entries = menu.iter().filter(|hit| {
                hit.score >= 0.80
                    && matches!(
                        hit.text.trim(),
                        "星空码" | "星空碼" | "星旅码" | "星旅碼" | "Star Code" | "StarCode"
                    )
            });
            if let Some(entry) = entries.next() {
                let point = center(entry.rect);
                if entries.next().is_some()
                    || !(0..490).contains(&point.0)
                    || !(400..720).contains(&point.1)
                {
                    return Err("未确认唯一的星空码入口，已取消拜访");
                }
                ui.click(point, 550)?;
                stage = Stage::Code;
                continue;
            }
        }
        if stage == Stage::Hud {
            let icon =
                panel::multiplayer(&frame).or_else(|| panel::home(&frame).then_some((130, 40)));
            if let Some(at) = icon {
                ui.perform(Command::AltClick(at), 650)?;
                stage = Stage::Multiplayer;
                continue;
            }
            let hud = frame.masked_read(REDACT, [0, 0, 300, 155])?;
            let has = |matches: fn(&str) -> bool| {
                hud.iter().any(|hit| {
                    hit.score >= 0.8 && matches(&hit.text.replace(' ', "").to_ascii_lowercase())
                })
            };
            if has(|s| s == "esc")
                && has(|s| {
                    s.strip_suffix("ms")
                        .is_some_and(|v| v.parse::<u16>().is_ok())
                })
            {
                ui.perform(Command::AltClick((130, 40)), 650)?;
                stage = Stage::Multiplayer;
                continue;
            }
            // Recovery may start inside nested menus. Re-identify the screen
            // after each back action and never back out once navigation starts.
            if menu_attempts > 0 {
                ui.perform(Command::Action("menu"), 650)?;
                menu_attempts -= 1;
                continue;
            }
        }
        ui.perform(Command::Wait, 250)?;
    }
    Err("未找到「使用星空码」，请打开该面板后重试")
}

fn check(panel: Panel, frame: &impl Screen, reader: &mut impl LineReader) -> Result<Panel> {
    Panel::detect(frame, reader)
        .filter(|next| panel.same(*next))
        .ok_or(PANEL_MOVED)
}

fn submit(
    ui: &impl Ui,
    code: &Code,
    reader: &mut impl LineReader,
    report: &impl Fn(status::Kind, &str),
    menu_attempts: u8,
) -> Result {
    let panel = open(ui, reader, menu_attempts)?;
    let frame = ui.capture()?;
    check(panel, &frame, reader)?;
    if !panel.region(&frame, reader, code) {
        return Err(MISMATCH);
    }
    let mut count = panel.row(&frame).occupied().count_ones();
    if count > 0 {
        ui.click(panel.focus(), 220)?;
        let mut retries = 2;
        while count > 0 {
            ui.perform(Command::Key(8), 120)?;
            let frame = ui.capture()?;
            let remaining = check(panel, &frame, reader)?
                .row(&frame)
                .occupied()
                .count_ones();
            if remaining > count || (remaining == count && retries == 0) {
                return Err("无法清除原有输入，已取消拜访");
            }
            if remaining == count {
                retries -= 1;
            }
            count = remaining;
        }
    }
    report(status::Kind::Progress, "正在逐位输入星空码");
    ui.click(panel.focus(), 220)?;
    for (index, &ch) in code.body.iter().enumerate() {
        let expected = (1u8 << index) - 1;
        for attempt in 0..4 {
            let frame = ui.capture()?;
            let seen = check(panel, &frame, reader)?.row(&frame).occupied();
            if seen == expected {
                break;
            }
            if seen & !expected != 0 || attempt == 3 {
                return Err(MISMATCH);
            }
            ui.perform(Command::Wait, 100)?;
        }
        ui.perform(Command::Character(ch), 120)?;
    }
    ui.perform(Command::Wait, 320)?;
    for _ in 0..3 {
        let frame = ui.capture()?;
        let found = check(panel, &frame, reader)?;
        if found.ready(&found.row(&frame), reader, code) && found.region(&frame, reader, code) {
            ui.click(found.submit, 0)?;
            return status::arrival(ui, reader, report);
        }
        ui.perform(Command::Wait, 150)?;
    }
    Err(MISMATCH)
}
