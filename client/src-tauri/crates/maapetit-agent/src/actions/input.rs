use std::time::{Duration, Instant};

use maa_framework::{
    common::MaaStatus, context::Context, controller::ControllerRef, sys, tasker::Tasker,
};

pub(super) fn run(context: &Context, f: impl FnOnce(&Session<'_>) -> bool) -> bool {
    // SAFETY: Maa owns this tasker throughout the synchronous action callback.
    // Keep the non-owning wrapper and its controller inside this call.
    let Ok(tasker) = (unsafe { Tasker::from_raw(context.tasker_handle(), false) }) else {
        return false;
    };
    let session = Session { tasker: &tasker };
    !tasker.stopping() && f(&session) && !tasker.stopping()
}

pub(super) struct Session<'a> {
    pub(super) tasker: &'a Tasker,
}

impl Session<'_> {
    pub(super) fn wait(&self, duration: Duration) -> bool {
        wait(duration, || !self.tasker.stopping())
    }

    pub(super) fn hold(&self, key: i32, duration: Duration) -> bool {
        let Some(controller) = self.tasker.controller() else {
            return false;
        };
        let Some(window) = GameWindow::foreground(&controller) else {
            return false;
        };
        if self.tasker.stopping() {
            return false;
        }
        // SAFETY: the controller is borrowed from the live callback tasker.
        let down = unsafe { sys::MaaControllerPostKeyDown(controller.raw(), key) };
        let held = controller.wait(down) == MaaStatus::SUCCEEDED
            && wait(duration, || window.active() && !self.tasker.stopping());
        // Release even if the game lost focus, the job failed or the user stopped.
        // SAFETY: same controller, still within the callback.
        let up = unsafe { sys::MaaControllerPostKeyUp(controller.raw(), key) };
        controller.wait(up) == MaaStatus::SUCCEEDED && held
    }
}

fn wait(duration: Duration, mut running: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while running() {
        let remaining = duration.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return true;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(40)));
    }
    false
}

#[cfg(windows)]
pub(super) struct GameWindow(pub(super) windows::Win32::Foundation::HWND);

#[cfg(windows)]
impl GameWindow {
    fn foreground(controller: &ControllerRef<'_>) -> Option<Self> {
        Self::connected(controller).filter(Self::active)
    }

    pub(super) fn connected(controller: &ControllerRef<'_>) -> Option<Self> {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowTextW};

        #[derive(serde::Deserialize)]
        struct Info {
            hwnd: usize,
        }

        let info: Info = serde_json::from_value(controller.info().ok()?).ok()?;
        let window = Self(HWND(info.hwnd as _));
        if info.hwnd == 0 {
            return None;
        }
        let mut buf = [0u16; 258];
        // SAFETY: both APIs validate the borrowed window handle and receive
        // the writable buffer and its length from the windows bindings.
        let len = unsafe { GetClassNameW(window.0, &mut buf) };
        let class = String::from_utf16(&buf[..len as usize]).ok()?;
        if !matches!(class.as_str(), "UnityWndClass" | "UnrealWindow") {
            return None;
        }
        // SAFETY: same as GetClassNameW above.
        let len = unsafe { GetWindowTextW(window.0, &mut buf) };
        let title = String::from_utf16(&buf[..len as usize]).ok()?;
        let title = title.trim();
        (title == "星布谷地"
            || title
                .strip_prefix("Petit")
                .is_some_and(|rest| rest.trim_start() == "Planet"))
        .then_some(window)
    }

    fn active(&self) -> bool {
        // SAFETY: no arguments or ownership transfer.
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() == self.0 }
    }
}

// Do not send global inputs until the target window can be verified.
#[cfg(not(windows))]
struct GameWindow;

#[cfg(not(windows))]
impl GameWindow {
    fn foreground(_: &ControllerRef<'_>) -> Option<Self> {
        None
    }
    fn active(&self) -> bool {
        false
    }
}
