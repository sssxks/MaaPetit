use super::{program, window, Report, Result};
use maa_framework::{buffer::MaaImageBuffer, common::Rect, controller::Controller, tasker::Tasker};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Button {
    Start,
    Update,
    Running,
}

impl Button {
    fn from_text(text: &str) -> Option<Self> {
        match text
            .split_whitespace()
            .collect::<String>()
            .to_ascii_lowercase()
            .as_str()
        {
            "启动" | "启动游戏" | "啟動" | "啟動遊戲" | "开始游戏" | "開始遊戲" | "start"
            | "startgame" => Some(Self::Start),
            "更新" | "更新游戏" | "游戏更新" | "更新遊戲" | "遊戲更新" | "update"
            | "updategame" => Some(Self::Update),
            "运行中" | "運行中" | "執行中" | "running" => Some(Self::Running),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Serialize, Default)]
pub(super) struct Clicks {
    start: u8,
    update: u8,
}

struct Launcher {
    hwnd: HWND,
    tasker: Tasker,
    controller: Controller,
    image: Option<MaaImageBuffer>,
}

#[derive(Deserialize)]
struct Hit {
    text: String,
    #[serde(rename = "box")]
    rect: Rect,
}

impl Launcher {
    fn connect(hwnd: HWND) -> Result<Self> {
        window::focus(hwnd)?;
        let resource = super::resources()?;
        let controller = super::controller(
            hwnd,
            maa_framework::sys::MaaWin32ScreencapMethod_PrintWindow,
            true,
        )?;
        let tasker = Tasker::new()?;
        tasker.bind(&resource, &controller)?;
        Ok(Self {
            hwnd,
            tasker,
            controller,
            image: None,
        })
    }

    fn button(&mut self) -> Option<(Button, Rect)> {
        if !window::foreground(self.hwnd)
            || !self
                .controller
                .wait(self.controller.post_screencap().ok()?)
                .succeeded()
        {
            return None;
        }
        self.image = self.controller.cached_image().ok();
        let image = self.image.as_ref()?;
        if !window::foreground(self.hwnd) {
            return None;
        }
        Self::labels(&self.tasker, image)?
            .into_iter()
            .find_map(|hit| Some((Button::from_text(&hit.text)?, hit.rect)))
    }

    fn labels(tasker: &Tasker, image: &MaaImageBuffer) -> Option<Vec<Hit>> {
        let (w, h) = (image.width(), image.height());
        let (left, top) = (w / 2, h * 3 / 4);
        #[derive(Serialize)]
        struct Query {
            roi: [i32; 4],
            expected: [&'static str; 1],
            threshold: f32,
        }
        let query = serde_json::to_string(&Query {
            roi: [left, top, w - left, h - top],
            expected: [".*"],
            threshold: 0.6,
        })
        .ok()?;
        let job = tasker.post_recognition("OCR", &query, image).ok()?;
        if !job.wait().succeeded() {
            return None;
        }
        // MaaTaskerPostRecognition returns a task id, distinct from the
        // recognition id on its last node.
        let task = tasker.get_task_detail(job.id).ok()??;
        let detail = task.nodes.into_iter().last()??.recognition?;
        #[derive(Deserialize)]
        struct Hits {
            filtered: Vec<Hit>,
        }
        let mut hits: Hits = serde_json::from_value(detail.detail).ok()?;
        hits.filtered.retain(|hit| {
            let rect = &hit.rect;
            rect.width > 0
                && rect.height > 0
                && rect.x >= left
                && rect.y >= top
                && rect.x.saturating_add(rect.width) <= w
                && rect.y.saturating_add(rect.height) <= h
        });
        Some(hits.filtered)
    }

    fn click(&mut self, state: Button, rect: Rect) -> Result<bool> {
        if state == Button::Running || !window::foreground(self.hwnd) {
            return Ok(false);
        }
        let (x, y) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
        if !self
            .controller
            .wait(self.controller.post_touch_move(0, x, y, 1)?)
            .succeeded()
        {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(200));
        let Some((current, rect)) = self.button() else {
            return Ok(false);
        };
        if current != state || !window::foreground(self.hwnd) {
            return Ok(false);
        }
        let (x, y) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
        Ok(self
            .controller
            .wait(self.controller.post_click(x, y)?)
            .succeeded())
    }
}

pub(super) fn launch(program: &Path, remaining: &mut Duration, report: &mut Report) -> Result<()> {
    let folder = program
        .parent()
        .ok_or("官方启动器路径无效")?
        .canonicalize()?;
    if window::game().is_some() {
        return Ok(());
    }
    let existing = window::launcher(&folder).is_some();
    let mut tick = Instant::now();
    if existing {
        report.launcher_switched = true;
        report.stage("switch_launcher");
    }
    // The running single-instance launcher still needs the game selection.
    let mut child = Command::new(program)
        .current_dir(&folder)
        .arg(format!("--game={}", program::GAME))
        .spawn()?;
    if existing {
        while tick.elapsed() < Duration::from_secs(3) && child.try_wait()?.is_none() {
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_secs(1));
    }
    report.stage("wait_launcher");
    let mut session: Option<Launcher> = None;
    let mut last_start = None;
    let mut last_update = None;
    let mut paused = false;
    while !remaining.is_zero() {
        if window::game().is_some() {
            return Ok(());
        }
        let current = window::launcher(&folder);
        if let Some(hwnd) = current {
            if session.as_ref().is_none_or(|s| s.hwnd != hwnd) {
                session = Some(report.bounded("connect_launcher", || Launcher::connect(hwnd))?);
                report.stage("launcher_button");
            }
        }
        let now = Instant::now();
        let away = current.is_some_and(|hwnd| !window::foreground(hwnd));
        if !paused && !away {
            *remaining = remaining.saturating_sub(now - tick);
        }
        tick = now;
        paused = away;
        if let Some(runtime) = session
            .as_mut()
            .filter(|s| Some(s.hwnd) == current && !away && !remaining.is_zero())
        {
            if let Some((state, rect)) = runtime.button() {
                report.button = Some(state);
                report.stage(if state == Button::Update {
                    "updating"
                } else {
                    "wait_game"
                });
                let pending = match state {
                    Button::Start => Some((&mut report.clicks.start, &mut last_start)),
                    Button::Update => Some((&mut report.clicks.update, &mut last_update)),
                    Button::Running => None,
                };
                if let Some((count, last)) = pending {
                    if *count < 3
                        && last.is_none_or(|at: Instant| at.elapsed() >= Duration::from_secs(10))
                        && runtime.click(state, rect)?
                    {
                        *count += 1;
                        *last = Some(Instant::now());
                        report.save();
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(500));
    }
    if let Some(bytes) = session.and_then(|s| s.image).and_then(|i| i.to_vec()) {
        report.screenshot(&bytes);
    }
    Err("等待官方启动器更新或启动游戏超时，请检查启动器提示。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "set MAAFW_BINARY_PATH to the directory containing MaaFramework"]
    fn recognizes_bottom_right_text_in_a_local_tasker() -> Result<()> {
        use maa_framework::{custom_controller::CustomControllerCallback, resource::Resource};
        struct Screen;
        impl CustomControllerCallback for Screen {
            fn connect(&self) -> bool {
                true
            }
            fn request_uuid(&self) -> Option<String> {
                Some("test".into())
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        crate::load_library("MaaFramework")?;
        let data = tempfile::tempdir()?;
        maa_framework::configure_logging(&data.path().to_string_lossy())?;
        let resource = Resource::new()?;
        resource.use_cpu()?;
        assert!(resource
            .post_bundle(&root.join("resource").to_string_lossy())?
            .wait()
            .succeeded());
        let controller = Controller::new_custom(Screen)?;
        assert!(controller.wait(controller.post_connection()?).succeeded());
        let tasker = Tasker::new()?;
        tasker.bind(&resource, &controller)?;
        let mut image = MaaImageBuffer::new()?;
        image.set_encoded(&std::fs::read(
            root.join("tests/fixtures/glenn_sell/glenn_sell_3_qty14_1star.png"),
        )?)?;
        let hits = Launcher::labels(&tasker, &image).ok_or("launcher OCR failed")?;
        assert!(hits.iter().any(|hit| hit.text.contains("出售物品")));
        assert!(hits
            .iter()
            .all(|hit| Button::from_text(&hit.text).is_none()));
        Ok(())
    }
    #[test]
    fn launcher_labels_are_whole_buttons() {
        for (text, expected) in [
            ("START GAME", Button::Start),
            ("更新遊戲", Button::Update),
            ("執行中", Button::Running),
        ] {
            assert_eq!(Button::from_text(text), Some(expected));
        }
        for text in [
            "即将启动游戏",
            "更新 50%",
            "更新启动器",
            "RUN",
            "Start other game",
        ] {
            assert_eq!(Button::from_text(text), None);
        }
    }
}
