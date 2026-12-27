//! Windows recovery runs inside the caller's existing task and input session.
mod cards;
mod drag;
mod friends;
mod home;
mod list;
#[cfg(test)]
mod tests;

use super::{
    claim::{
        center, colors,
        visit::{self, Code},
        Command, Point, Result, Roi, Screen, Ui,
    },
    input::{self, HeldKeys, Session},
    key, message,
    movement::{self, Step},
    vision::TextHit,
    zh,
};
use maa_framework::{context::Context, custom::ActionArgs};
use std::time::{Duration, Instant};

pub(super) const DEFAULT_ROUTE: [Step; 4] = [
    Step::Hold(b'S', Duration::from_secs(2)),
    Step::Hold(b'D', Duration::from_millis(700)),
    Step::Hold(b'S', Duration::from_millis(2500)),
    Step::Hold(b'D', Duration::from_secs(2)),
];

/// A configured code must validate before the first game input. Missing
/// or malformed text must never fall back to visiting a random friend.
pub(super) struct Destination {
    pub(super) code: Option<Code>,
}

impl Destination {
    pub(super) fn parse(enabled: bool, value: Option<&str>) -> Result<Self> {
        let code = if enabled {
            Some(
                value
                    .and_then(Code::parse)
                    .ok_or("请填写有效的星空码，国际服请保留区服前缀。")?,
            )
        } else {
            None
        };
        Ok(Self { code })
    }
}

struct Plan {
    code: Option<Code>,
    steps: Vec<Step>,
}

fn plan(param: &str) -> Result<Plan> {
    let value: serde_json::Value =
        serde_json::from_str(if param.is_empty() { "{}" } else { param })
            .map_err(|_| "自动复位参数格式无效。")?;
    if !value.is_object() && !value.is_null() {
        return Err("自动复位参数必须是对象。");
    }
    let steps = match value.get("custom_movement").map(|v| v.as_bool()) {
        Some(None) => return Err("回家后自定义移动开关无效。"),
        Some(Some(false)) => Vec::new(),
        _ if value.get("movements").is_none() => DEFAULT_ROUTE.into(),
        _ => movement::parse(param)
            .map_err(|_| "移动步骤无效，请检查方向及 0.01 到 30 秒的时长。")?,
    };
    let use_code = value
        .get("use_star_code")
        .map(|value| value.as_bool().ok_or("使用指定星空码复位开关无效。"))
        .transpose()?
        .unwrap_or(false);
    let Destination { code } = Destination::parse(use_code, value["star_code"].as_str())?;
    Ok(Plan { code, steps })
}

trait Host: Ui {
    fn stopped(&self) -> bool;
    fn visit_code(&self, ui: &impl Ui, code: &Code, report: impl Fn(visit::Kind, &str)) -> Result {
        visit::visit(ui, code, report)
    }
    fn send(&self, command: Command, delay: u64, deadline: Option<Instant>) -> Result;
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn main<'a>(&'a self, frame: &Self::Screen<'a>) -> Result<bool>;
    fn door<'a>(&'a self, frame: &Self::Screen<'a>) -> Option<Point> {
        visit::home_point(frame)
    }
    fn drag(&self, from: i32, to: i32, deadline: Option<Instant>) -> Result;
}

impl Host for Session<'_> {
    fn send(&self, command: Command, delay: u64, deadline: Option<Instant>) -> Result {
        let remaining = || {
            deadline
                .map(|d| d.saturating_duration_since(Instant::now()))
                .unwrap_or(Duration::MAX)
        };
        let error = "任务已停止或游戏不在前台。";
        match command {
            Command::Hold(key, ms) => {
                let binding =
                    key::movement_binding(self.context, key).ok_or("移动按键配置无效。")?;
                let duration = Duration::from_millis(ms).min(remaining());
                if duration.is_zero() || !self.press(binding, duration) {
                    return Err(error);
                }
            }
            Command::AltClick((x, y)) => {
                let cursor =
                    key::resolve(self.context, "cursor").ok_or("显示鼠标按键配置无效。")?;
                if remaining().is_zero() {
                    return Err(error);
                }
                let mut held = HeldKeys::begin(self, &[cursor])?;
                held.wait(self, Duration::from_millis(80).min(remaining()))?;
                if remaining().is_zero() || !self.click(x, y) {
                    return Err(error);
                }
                held.wait(self, Duration::from_millis(30).min(remaining()))?;
                held.release()?;
            }
            _ => return self.perform(command, delay),
        }
        self.wait(Duration::from_millis(delay).min(remaining()))
            .then_some(())
            .ok_or(error)
    }
    fn stopped(&self) -> bool {
        self.stopping()
    }
    fn main<'a>(&'a self, frame: &Self::Screen<'a>) -> Result<bool> {
        frame.main_detected().ok_or("主界面识别失败。")
    }
    fn drag(&self, from: i32, to: i32, deadline: Option<Instant>) -> Result {
        drag::drag(self, from, to, deadline)
    }
}

struct Task<'a, H> {
    host: &'a H,
    deadline: Option<Instant>,
    report: &'a dyn Fn(Option<visit::Kind>, &str),
}

// The same cancellation boundary applies to every star-code character and click.
impl<H: Host> Ui for Task<'_, H> {
    type Screen<'b>
        = H::Screen<'b>
    where
        Self: 'b;
    fn capture(&self) -> Result<Self::Screen<'_>> {
        self.check()?;
        let frame = self.host.capture()?;
        self.check()?;
        Ok(frame)
    }
    fn perform(&self, command: Command, delay: u64) -> Result {
        self.check()?;
        let remaining = self.deadline.map_or(u64::MAX, |d| {
            d.saturating_duration_since(self.host.now()).as_millis() as u64
        });
        let command = match command {
            Command::Hold(key, ms) => Command::Hold(key, ms.min(remaining)),
            other => other,
        };
        if remaining == 0 {
            return Err("任务已到时。");
        }
        self.host
            .send(command, delay.min(remaining), self.deadline)?;
        self.check()
    }
}

fn inside(hit: &TextHit, [x, y, w, h]: Roi) -> bool {
    let (cx, cy) = center(hit.rect);
    (x..x + w).contains(&cx) && (y..y + h).contains(&cy)
}

fn unique(hits: &[TextHit], label: &str, roi: Roi) -> Option<Point> {
    let mut found = hits.iter().filter(|h| h.text == label && inside(h, roi));
    let point = center(found.next()?.rect);
    found.next().is_none().then_some(point)
}

impl<H: Host> Task<'_, H> {
    fn check(&self) -> Result {
        if self.host.stopped()
            || self
                .deadline
                .is_some_and(|d| d.saturating_duration_since(self.host.now()).as_millis() == 0)
        {
            return Err("任务已停止或到时。");
        }
        Ok(())
    }
    fn log(&self, text: &str) {
        if self.check().is_ok() {
            (self.report)(None, text);
        }
    }
    fn wait(&self, ms: u64) -> Result {
        self.perform(Command::Wait, ms)
    }
    fn poll(&self, until: Instant, ms: u64, timeout: &'static str) -> Result {
        let left = until.saturating_duration_since(self.host.now());
        if left.is_zero() {
            return Err(timeout);
        }
        self.wait(ms.min(left.as_millis().max(1) as u64))
    }
    fn labels(&self, frame: &impl Screen, roi: Roi) -> Result<Vec<TextHit>> {
        self.check()?;
        let mut hits = frame.read(roi)?;
        self.check()?;
        hits.retain_mut(|h| {
            if h.rect.width <= 0 || h.rect.height <= 0 || !inside(h, roi) {
                return false;
            }
            h.text = zh::normalize(&h.text);
            h.text.retain(|c| !c.is_whitespace());
            !h.text.is_empty()
        });
        Ok(hits)
    }
    fn recover(&self, code: Option<&Code>, steps: &[Step], for_fishing: bool) -> Result {
        self.check()?;
        if let Some(code) = code {
            self.log("正在使用指定星空码拜访。");
            self.check()?;
            self.host.visit_code(self, code, |kind, text| {
                if self.check().is_ok() {
                    (self.report)(Some(kind), text);
                }
            })?;
        } else {
            self.friends()?;
        }
        self.home()?;
        for step in steps {
            match *step {
                Step::Hold(key, time) => {
                    self.perform(Command::Hold(key, time.as_millis() as u64), 0)
                }
                Step::Wait(time) => self.wait(time.as_millis() as u64),
            }
            .map_err(|_| "回家后移动失败，停止任务。")?;
        }
        self.check()?;
        self.log(if steps.is_empty() {
            "已回家，留在落地点。"
        } else {
            "已完成回家后的移动。"
        });
        if for_fishing {
            self.perform(Command::Hold(b'W', 1000), 0)?;
            for _ in 0..3 {
                self.perform(Command::Turn(240, 0), 60)
                    .map_err(|_| "向右转动视角失败，停止任务。")?;
            }
            self.log("已向前走 1 秒，视角右转约 90°。");
        }
        self.check()
    }
}

/// Other native actions may reuse their session and supply an absolute deadline.
pub(super) fn recover_position(
    session: &Session<'_>,
    node: &str,
    deadline: Option<Instant>,
    code: Option<&Code>,
    steps: &[Step],
    for_fishing: bool,
) -> bool {
    let task = Task {
        host: session,
        deadline,
        report: &|kind, text| match kind {
            Some(kind) => visit::notify(session.context, node, kind, text),
            None => message::notify(session.context, node, &format!("自动复位：{text}")),
        },
    };
    match task.recover(code, steps, for_fishing) {
        Ok(()) => true,
        Err(reason) => {
            task.log(reason);
            false
        }
    }
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    let plan = match plan(args.param) {
        Ok(plan) => plan,
        Err(reason) => {
            message::notify(context, args.node_name, &format!("自动复位：{reason}"));
            return false;
        }
    };
    input::run(context, |session| {
        recover_position(
            session,
            args.node_name,
            None,
            plan.code.as_ref(),
            &plan.steps,
            false,
        )
    })
}
