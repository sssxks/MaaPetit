//! Windows preparation runs before the desktop owns a task queue. It loads
//! MaaFramework locally and discards the old controller after a hot restart.
mod launcher;
mod program;
mod window;
pub(crate) use window::focus;

use crate::actions::start_game::{execute, Outcome};
use chrono::Local;
use maa_framework::{
    controller::Controller, custom::FnAction, resource::Resource, sys, tasker::Tasker,
};
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    fs,
    io::Write,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Options {
    #[serde(rename = "StartGameProgram")]
    program: Option<Program>,
    #[serde(rename = "StartGameTimeout")]
    timeout: Option<Timeout>,
}

#[derive(Deserialize)]
struct Program {
    #[serde(default)]
    path: String,
}
#[derive(Deserialize)]
struct Timeout {
    seconds: Number,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Number {
    Text(String),
    Seconds(u64),
}

impl Number {
    fn parse(&self) -> Option<u64> {
        match self {
            Self::Text(s) => s.trim().parse().ok(),
            Self::Seconds(n) => Some(*n),
        }
    }
}

impl Options {
    fn limit(&self) -> Result<Duration> {
        let seconds = self
            .timeout
            .as_ref()
            .map_or(Some(900), |t| t.seconds.parse());
        Ok(Duration::from_secs(
            seconds
                .filter(|n| (30..=900).contains(n))
                .ok_or("启动等待上限应在30至900秒之间。")?,
        ))
    }
}

#[derive(Clone, Serialize)]
struct Report {
    #[serde(skip)]
    path: PathBuf,
    stage: &'static str,
    success: bool,
    already_running: bool,
    launcher_switched: bool,
    button: Option<launcher::Button>,
    clicks: launcher::Clicks,
    game_hwnd: Option<usize>,
    game_class: Option<String>,
    screencap: Option<&'static str>,
    restarts: u8,
    previous_game_hwnd: Option<usize>,
    screenshot: Option<String>,
    reason: Option<String>,
}

impl Report {
    fn new() -> Self {
        let filename = format!("{}-launch.json", Local::now().format("%Y%m%d-%H%M%S-%6f"));
        Self {
            path: crate::data_dir().join("logs/startup").join(filename),
            stage: "launch",
            success: false,
            already_running: false,
            launcher_switched: false,
            button: None,
            clicks: launcher::Clicks::default(),
            game_hwnd: None,
            game_class: None,
            screencap: None,
            restarts: 0,
            previous_game_hwnd: None,
            screenshot: None,
            reason: None,
        }
    }

    fn save(&self) {
        let write = || -> Result<()> {
            let dir = self.path.parent().ok_or("缺少启动记录目录")?;
            fs::create_dir_all(dir)?;
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer_pretty(&mut file, self)?;
            file.flush()?;
            file.persist(&self.path)?;
            Ok(())
        };
        if let Err(error) = write() {
            eprintln!("写入启动记录失败：{error}");
        }
    }

    fn stage(&mut self, name: &'static str) {
        if self.stage != name {
            self.stage = name;
            self.save();
        }
    }

    fn screenshot(&mut self, bytes: &[u8]) {
        let name = format!("{}-launcher.png", Local::now().format("%Y%m%d-%H%M%S-%6f"));
        if fs::write(self.path.with_file_name(&name), bytes).is_ok() {
            self.screenshot = Some(format!("logs/startup/{name}"));
        }
    }

    // Native startup or cleanup can block indefinitely. This helper process
    // owns no user tasks or game process and is safe to end on timeout.
    fn bounded<T>(&mut self, stage: &'static str, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.stage(stage);
        let mut copy = self.clone();
        let (tx, rx) = mpsc::channel::<()>();
        let guard = thread::spawn(move || {
            if matches!(
                rx.recv_timeout(Duration::from_secs(30)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                copy.reason = Some(format!("启动初始化超时（{stage}），本轮停止。"));
                copy.save();
                std::process::exit(1);
            }
        });
        let result = f();
        drop(tx);
        let _ = guard.join();
        result
    }
}

fn resources() -> Result<Resource> {
    let resource = Resource::new()?;
    resource.use_cpu()?;
    if !resource.post_bundle("resource")?.wait().succeeded() {
        return Err("无法加载启动所需的项目资源。".into());
    }
    Ok(resource)
}

fn controller(hwnd: HWND, method: u32, launcher: bool) -> Result<Controller> {
    let seize = u64::from(sys::MaaWin32InputMethod_Seize);
    let controller = Controller::new_win32(hwnd.0, method.into(), seize, seize)?;
    if launcher {
        controller.set_screenshot_target_long_side(1280)?;
    } else {
        controller.set_screenshot_target_short_side(720)?;
    }
    if !controller.wait(controller.post_connection()?).succeeded() {
        return Err("无法连接启动所需的窗口。".into());
    }
    Ok(controller)
}

fn enter_game(report: &mut Report, hwnd: HWND, remaining: Duration) -> Result<Outcome> {
    let started = Instant::now();
    report.bounded("focus_game", || Ok(window::focus(hwnd)?))?;
    let resource = report.bounded("load_game_resource", resources)?;
    let (tx, rx) = mpsc::channel();
    resource.register_custom_action(
        "maapetit.start_game",
        Box::new(FnAction::new(move |context, args| {
            let status = execute(context, args);
            let _ = tx.send(status);
            status == Outcome::Ready
        })),
    )?;
    let (tasker, method) = report.bounded("connect_game", || {
        let (controller, method) =
            match controller(hwnd, sys::MaaWin32ScreencapMethod_ScreenDC, false) {
                Ok(c) => (c, "ScreenDC"),
                Err(_) => (
                    controller(hwnd, sys::MaaWin32ScreencapMethod_PrintWindow, false)?,
                    "PrintWindow",
                ),
            };
        let tasker = Tasker::new()?;
        tasker.bind(&resource, &controller)?;
        Ok((tasker, method))
    })?;
    report.screencap = Some(method);
    report.stage("enter_game");
    let setup = started.elapsed();
    let rest = remaining.saturating_sub(setup);
    if rest.is_zero() {
        return Err("启动等待时间已用完。".into());
    }
    let args = serde_json::json!({
        "MaaPetit_StartGame":{"custom_action_param":{
            "timeout":rest.as_secs().max(1),"bootstrap":true,"allow_restart":report.restarts<3
        }},
        "MaaPetit_NetworkReconnect":{"custom_action_param":settings::reconnect()}
    });
    let ok = tasker
        .post_task("MaaPetit_StartGame", &args.to_string())?
        .wait()
        .succeeded();
    let outcome = rx.try_recv().unwrap_or(Outcome::Failed);
    report.bounded("close_game_session", || {
        let stop = tasker.post_stop()?;
        // SAFETY: both the stop id and live tasker belong to this session.
        unsafe {
            sys::MaaTaskerWait(tasker.raw(), stop);
        }
        drop(tasker);
        drop(resource);
        Ok(())
    })?;
    Ok(match outcome {
        Outcome::Ready if ok => Outcome::Ready,
        Outcome::Restart(elapsed) => Outcome::Restart(elapsed + setup),
        _ => Outcome::Failed,
    })
}

fn prepare(json: &str, report: &mut Report) -> Result<()> {
    let options: Options = serde_json::from_str(json)?;
    let mut remaining = options.limit()?;
    crate::load_library("MaaFramework")?;
    let logs = crate::data_dir().join("logs/startup/framework");
    fs::create_dir_all(&logs)?;
    maa_framework::configure_logging(&logs.to_string_lossy())?;
    maa_framework::set_save_on_error(false)?;
    report.already_running = window::game().is_some();
    if !report.already_running {
        let path = program::resolve(options.program.as_ref().map_or("", |p| p.path.as_str()))?;
        launcher::launch(&path, &mut remaining, report)?;
    }
    while !remaining.is_zero() {
        let (hwnd, class) = window::game().ok_or("游戏窗口已关闭。")?;
        report.game_hwnd = Some(hwnd.0 as usize);
        report.game_class = Some(class);
        match enter_game(report, hwnd, remaining)? {
            Outcome::Ready => return Ok(()),
            Outcome::Failed => {
                return Err("尚未完成进入游戏，请检查 logs/startup 中的记录。".into())
            }
            Outcome::Restart(elapsed) => remaining = remaining.saturating_sub(elapsed),
        }
        report.previous_game_hwnd = report.game_hwnd;
        report.restarts += 1;
        report.stage("wait_restart");
        let start = Instant::now();
        let mut disappeared = false;
        loop {
            if start.elapsed() >= remaining {
                return Err("等待更新后的游戏窗口超时。".into());
            }
            disappeared |= !window::alive(hwnd);
            if window::game().is_some_and(|(next, _)| next != hwnd || disappeared) {
                break;
            }
            if !disappeared && start.elapsed() >= Duration::from_secs(15) {
                return Err("重启确认后原游戏窗口仍未关闭，请检查游戏提示。".into());
            }
            thread::sleep(Duration::from_millis(250));
        }
        remaining = remaining.saturating_sub(start.elapsed());
    }
    Err("启动等待时间已用完，请检查游戏更新或登录提示。".into())
}

pub(super) fn run(json: &str) -> Result<()> {
    let mut report = Report::new();
    report.save();
    let result = prepare(json, &mut report);
    match &result {
        Ok(()) => {
            report.success = true;
            report.stage = "ready";
        }
        Err(error) => report.reason = Some(error.to_string()),
    }
    report.save();
    result
}

mod settings;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_desktop_timeout_strings_and_rejects_invalid_limits() {
        let opts: Options =
            serde_json::from_str(r#"{"StartGameTimeout":{"seconds":"30"}}"#).unwrap();
        assert_eq!(opts.limit().unwrap(), Duration::from_secs(30));
        for n in [0, 29, 901] {
            let opts: Options =
                serde_json::from_value(serde_json::json!({"StartGameTimeout":{"seconds":n}}))
                    .unwrap();
            assert!(opts.limit().is_err());
        }
    }
}
