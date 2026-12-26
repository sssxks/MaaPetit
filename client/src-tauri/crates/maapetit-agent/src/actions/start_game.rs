mod decision;

use std::time::{Duration, Instant};

use maa_framework::{context::Context, custom::ActionArgs, sys};
use serde::Deserialize;
use windows::Win32::Foundation::HWND;

use super::{
    input::{self, GameWindow, Session},
    message,
};
use decision::{decide, Line, Step};

pub(crate) fn window_class(hwnd: HWND) -> Option<String> {
    GameWindow(hwnd).class()
}

#[derive(Default, Deserialize)]
struct Params {
    timeout: Option<u64>,
    #[serde(default)]
    bootstrap: bool,
    #[serde(default)]
    allow_restart: bool,
}

impl Params {
    fn limit(&self) -> Duration {
        Duration::from_secs(
            self.timeout
                .unwrap_or(900)
                .clamp(if self.bootstrap { 1 } else { 30 }, 900),
        )
    }
}

#[derive(Default, Deserialize)]
struct Network {
    enabled: Option<bool>,
    max_retries: Option<u32>,
    max_wait_seconds: Option<u64>,
}

fn network(context: &Context) -> Network {
    #[derive(Deserialize)]
    struct Node {
        custom_action_param: Network,
    }
    context
        .get_node_data("MaaPetit_NetworkReconnect")
        .ok()
        .flatten()
        .and_then(|data| serde_json::from_str::<Node>(&data).ok())
        .map(|node| node.custom_action_param)
        .unwrap_or_default()
}

fn observe(session: &Session<'_>, entered: bool, passes: u8) -> Option<Step> {
    let frame = session.capture()?.masked_uid()?;
    let (w, h) = (frame.width() as i32, frame.height() as i32);
    if !(1.53..=2.62).contains(&(w as f64 / h as f64)) {
        return None;
    }
    let lines = frame
        .ocr([0, 0, w, h])?
        .into_iter()
        .map(Line::read)
        .collect::<Vec<_>>();
    Some(decide(&lines, (w, h), entered, passes))
}

fn alt_click(session: &Session<'_>, x: i32, y: i32) -> bool {
    let Some((controller, _)) = session.foreground() else {
        return false;
    };
    // SAFETY: both jobs use the live controller for this callback. Release Alt
    // on cancellation, foreground loss and failure of the down job too.
    let down = unsafe { sys::MaaControllerPostKeyDown(controller.raw(), 0x12) };
    let ok = controller.wait(down).succeeded() && session.click(x, y);
    // SAFETY: the controller is still borrowed and the up event balances down.
    let up = unsafe { sys::MaaControllerPostKeyUp(controller.raw(), 0x12) };
    controller.wait(up).succeeded() && ok
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ready,
    Restart(Duration),
    Failed,
}

fn enter(session: &Session<'_>, node: &str, params: Params) -> Outcome {
    let log = |text| message::write(node, text);
    let limit = params.limit();
    let network = network(session.context);
    let mut spent = Duration::ZERO;
    let mut entered = false;
    let mut prompted = false;
    let mut passes = 0;
    let mut next_click = Duration::ZERO;
    let mut retries = 0;
    let mut disconnected = None;
    log("正在检测《星布谷地》启动与主页状态……");
    while spent < limit && !session.stopping() {
        let Some(game) = session
            .tasker
            .controller()
            .and_then(|c| GameWindow::connected(&c))
        else {
            log("游戏窗口已关闭或未连接。");
            return Outcome::Failed;
        };
        if !game.active() {
            session.wait(Duration::from_millis(250));
            continue;
        }
        let start = Instant::now();
        let step = observe(session, entered, passes);
        spent += start.elapsed();
        if !game.active() || session.stopping() || spent >= limit {
            continue;
        }
        let now = Instant::now();
        let delay = match step {
            Some(Step::Ready) => {
                log("已进入《星布谷地》游戏主页。");
                return Outcome::Ready;
            }
            Some(Step::Login) => {
                if !prompted {
                    log("检测到账号登录弹窗，请手动完成登录后程序将继续自动进入游戏。");
                    prompted = true;
                }
                1000
            }
            Some(Step::Wait) | None => 750,
            Some(Step::BlockedNetwork) => {
                log("网络异常，未找到可安全点击的重连按钮。");
                return Outcome::Failed;
            }
            Some(_) if spent < next_click => 350,
            Some(action) => {
                let ((x, y), pause, cooldown) = match action {
                    Step::Start(at) => (at, 1600, 2200),
                    Step::Enter(at) => (at, 2000, 2200),
                    Step::Update(at) => (at, 1500, 2000),
                    Step::Restart(at) => (at, 1000, 2000),
                    Step::Dismiss(at) | Step::Pass(at) => (at, 800, 1200),
                    Step::Reconnect(at) => {
                        let since = *disconnected.get_or_insert(spent);
                        if !network.enabled.unwrap_or(true)
                            || retries >= network.max_retries.unwrap_or(3).clamp(1, 20)
                            || spent - since
                                >= Duration::from_secs(
                                    network.max_wait_seconds.unwrap_or(90).clamp(10, 600),
                                )
                        {
                            log("网络重连未启用或已达到上限。");
                            return Outcome::Failed;
                        }
                        retries += 1;
                        (at, 1500, 3000)
                    }
                    _ => unreachable!("non-input steps handled above"),
                };
                let clicked = if matches!(action, Step::Pass(_)) && passes > 0 {
                    alt_click(session, x, y)
                } else {
                    session.click(x, y)
                };
                next_click = spent + Duration::from_millis(pause + cooldown);
                if clicked {
                    match action {
                        Step::Enter(_) => entered = true,
                        Step::Pass(_) => passes += 1,
                        Step::Restart(_) if params.allow_restart => {
                            log("已确认重启，等待游戏窗口重新打开。");
                            // An update fade-in may swallow the first click. Check
                            // again on the same foreground window before retrying.
                            if session.wait(Duration::from_millis(2500)) && game.active() {
                                if let Some(Step::Restart((x, y))) =
                                    observe(session, entered, passes)
                                {
                                    session.click(x, y);
                                }
                            }
                            return Outcome::Restart(spent + now.elapsed());
                        }
                        _ => {}
                    }
                }
                pause
            }
        };
        session.wait(Duration::from_millis(delay).min(limit.saturating_sub(spent)));
        spent += now.elapsed();
    }
    if !session.stopping() {
        log("等待进入游戏主页超时，请检查登录或更新提示。");
    }
    Outcome::Failed
}

pub(crate) fn execute(context: &Context, args: &ActionArgs<'_>) -> Outcome {
    let Ok(params) = serde_json::from_str::<Params>(args.param) else {
        return Outcome::Failed;
    };
    let mut result = Outcome::Failed;
    input::run(context, |session| {
        result = enter(session, args.node_name, params);
        result == Outcome::Ready
    });
    result
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    execute(context, args) == Outcome::Ready
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_spends_remaining_seconds_without_a_new_thirty_second_minimum() {
        let mut params = Params {
            timeout: Some(4),
            ..Default::default()
        };
        assert_eq!(params.limit(), Duration::from_secs(30));
        params.bootstrap = true;
        assert_eq!(params.limit(), Duration::from_secs(4));
    }
}
