use std::time::{Duration, Instant};

use super::key::{Binding, Button};
use maa_framework::{
    common::MaaStatus, context::Context, controller::ControllerRef, sys, tasker::Tasker,
};

pub(super) fn run(context: &Context, f: impl FnOnce(&Session<'_>) -> bool) -> bool {
    // SAFETY: Maa owns this tasker throughout the synchronous action callback.
    // Keep the non-owning wrapper and its controller inside this call.
    let Ok(tasker) = (unsafe { Tasker::from_raw(context.tasker_handle(), false) }) else {
        return false;
    };
    let session = Session {
        tasker: &tasker,
        context,
    };
    !session.stopping() && f(&session) && !session.stopping()
}

pub(super) struct Session<'a> {
    pub(super) tasker: &'a Tasker,
    pub(super) context: &'a Context,
}

impl Session<'_> {
    pub(super) fn stopping(&self) -> bool {
        self.tasker.stopping()
    }

    pub(super) fn wait(&self, duration: Duration) -> bool {
        wait(duration, || !self.stopping())
    }

    pub(super) fn foreground(&self) -> Option<(ControllerRef<'_>, GameWindow)> {
        let controller = self.tasker.controller()?;
        let window = GameWindow::foreground(&controller)?;
        (!self.stopping()).then_some((controller, window))
    }

    pub(super) fn click(&self, x: i32, y: i32) -> bool {
        let Some((controller, _)) = self.foreground() else {
            return false;
        };
        // SAFETY: the controller belongs to the live action callback.
        let id = unsafe { sys::MaaControllerPostClick(controller.raw(), x, y) };
        controller.wait(id).succeeded()
    }

    #[cfg(windows)]
    pub(super) fn alt_click(&self, x: i32, y: i32) -> bool {
        let Some((controller, _)) = self.foreground() else {
            return false;
        };
        // SAFETY: both jobs use the live controller for this callback. Release Alt
        // on cancellation, foreground loss and failure of the down job too.
        let down = unsafe { sys::MaaControllerPostKeyDown(controller.raw(), 0x12) };
        let ok = controller.wait(down).succeeded() && self.click(x, y);
        // SAFETY: the controller is still borrowed and the up event balances down.
        let up = unsafe { sys::MaaControllerPostKeyUp(controller.raw(), 0x12) };
        controller.wait(up).succeeded() && ok
    }

    /// Deliver one literal game character without exposing it to the clipboard,
    /// an IME or the framework's text-input diagnostics.
    #[cfg(windows)]
    pub(super) fn input_character(&self, ch: u8) -> bool {
        use windows::Win32::{
            Foundation::{LPARAM, WPARAM},
            UI::WindowsAndMessaging::{PostMessageW, WM_CHAR},
        };
        let Some((_, window)) = self.foreground() else {
            return false;
        };
        if !ch.is_ascii_alphanumeric() {
            return false;
        }
        // SAFETY: the active game window receives a value, never a pointer.
        unsafe { PostMessageW(Some(window.0), WM_CHAR, WPARAM(ch.into()), LPARAM(1)).is_ok() }
    }

    pub(super) fn turn(&self, dx: i32, dy: i32) -> bool {
        let Some((controller, window)) = self.foreground() else {
            return false;
        };
        // SAFETY: the borrowed controller remains valid until the action returns.
        let id = unsafe { sys::MaaControllerPostRelativeMove(controller.raw(), dx, dy) };
        controller.wait(id).succeeded() && window.active() && !self.stopping()
    }

    pub(super) fn swipe(&self, from: (i32, i32), to: (i32, i32), duration: Duration) -> bool {
        let Ok(ms) = i32::try_from(duration.as_millis()) else {
            return false;
        };
        let Some((controller, window)) = self.foreground() else {
            return false;
        };
        // SAFETY: the controller belongs to the live action callback.
        let id = unsafe {
            sys::MaaControllerPostSwipe(controller.raw(), from.0, from.1, to.0, to.1, ms)
        };
        controller.wait(id).succeeded() && window.active() && !self.stopping()
    }

    pub(super) fn press(&self, binding: Binding, duration: Duration) -> bool {
        let Some((controller, window)) = self.foreground() else {
            return false;
        };
        let running = || window.active() && !self.stopping();
        let key = match binding {
            Binding::Mouse(button) => {
                let pulse = if duration.is_zero() {
                    Duration::from_millis(50)
                } else {
                    duration
                };
                let Some(press) = HeldMouse::down(button) else {
                    return false;
                };
                let held = wait(pulse, running);
                return press.release() && held;
            }
            Binding::Key(code) => i32::from(code),
        };
        if duration.is_zero() {
            // SAFETY: the controller belongs to the live action callback.
            let id = unsafe { sys::MaaControllerPostClickKey(controller.raw(), key) };
            return controller.wait(id).succeeded();
        }
        // SAFETY: the controller is borrowed from the live callback tasker.
        let down = unsafe { sys::MaaControllerPostKeyDown(controller.raw(), key) };
        let held = controller.wait(down) == MaaStatus::SUCCEEDED && wait(duration, running);
        // Release even if the game lost focus, the job failed or the user stopped.
        // SAFETY: same controller, still within the callback.
        let up = unsafe { sys::MaaControllerPostKeyUp(controller.raw(), key) };
        controller.wait(up) == MaaStatus::SUCCEEDED && held
    }
}

#[cfg(windows)]
pub(super) fn mouse(button: Button, down: bool) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let (press, release, data) = match button {
        Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
        Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        Button::X1 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
        Button::X2 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: if down { press } else { release },
                mouseData: data,
                ..Default::default()
            },
        },
    };
    // SAFETY: the union contains MOUSEINPUT matching INPUT_MOUSE and the
    // slice lives through this synchronous call.
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}

#[cfg(not(windows))]
pub(super) fn mouse(_: Button, _: bool) -> bool {
    false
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

        #[derive(serde::Deserialize)]
        struct Info {
            hwnd: usize,
        }

        let info: Info = serde_json::from_value(controller.info().ok()?).ok()?;
        let window = Self(HWND(info.hwnd as _));
        if info.hwnd == 0 {
            return None;
        }
        window.class()?;
        Some(window)
    }

    pub(super) fn class(&self) -> Option<String> {
        use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowTextW};
        let mut buf = [0u16; 258];
        // SAFETY: both APIs validate the borrowed window handle and receive
        // the writable buffer and its length from the windows bindings.
        let len = unsafe { GetClassNameW(self.0, &mut buf) };
        let class = String::from_utf16(&buf[..len as usize]).ok()?;
        if !matches!(class.as_str(), "UnityWndClass" | "UnrealWindow") {
            return None;
        }
        // SAFETY: same as GetClassNameW above.
        let len = unsafe { GetWindowTextW(self.0, &mut buf) };
        let title = String::from_utf16(&buf[..len as usize]).ok()?;
        let title = title.trim();
        (title == "星布谷地"
            || title
                .strip_prefix("Petit")
                .is_some_and(|rest| rest.trim_start() == "Planet"))
        .then_some(class)
    }

    pub(super) fn active(&self) -> bool {
        // SAFETY: no arguments or ownership transfer.
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() == self.0 }
    }
}

// Do not send global inputs until the target window can be verified.
#[cfg(not(windows))]
pub(super) struct GameWindow;

#[cfg(not(windows))]
impl GameWindow {
    fn foreground(_: &ControllerRef<'_>) -> Option<Self> {
        None
    }
    pub(super) fn active(&self) -> bool {
        false
    }
}

/// Keep a button owned until an up event succeeds, including on early returns.
pub(super) struct HeldMouse(Option<Button>);

impl HeldMouse {
    pub(super) fn down(button: Button) -> Option<Self> {
        mouse(button, true).then(|| Self(Some(button)))
    }

    pub(super) fn release(mut self) -> bool {
        let Some(button) = self.0 else {
            return true;
        };
        if !mouse(button, false) {
            return false;
        }
        self.0 = None;
        true
    }
}

impl Drop for HeldMouse {
    fn drop(&mut self) {
        if let Some(button) = self.0 {
            mouse(button, false);
        }
    }
}
const INPUT_ERROR: &str = "游戏失去焦点或输入中断。";
pub(super) struct HeldKeys<'a> {
    controller: ControllerRef<'a>,
    window: GameWindow,
    keys: Vec<i32>,
}

impl<'a> HeldKeys<'a> {
    pub(super) fn begin(
        session: &'a Session<'_>,
        bindings: &[Binding],
    ) -> Result<Self, &'static str> {
        let (controller, window) = session.foreground().ok_or(INPUT_ERROR)?;
        let mut held = Self {
            controller,
            window,
            keys: vec![],
        };
        for binding in bindings {
            let Binding::Key(key) = binding else {
                return Err("移动按键配置无效。");
            };
            if !held.window.active() || session.stopping() {
                return Err(INPUT_ERROR);
            }
            let key = i32::from(*key);
            if held.keys.contains(&key) {
                return Err("移动按键配置无效。");
            }
            held.keys.push(key);
            // SAFETY: this guard borrows the callback's controller and records
            // every pending down before submitting it so Drop also handles failures.
            let id = unsafe { sys::MaaControllerPostKeyDown(held.controller.raw(), key) };
            if !held.controller.wait(id).succeeded() {
                return Err(INPUT_ERROR);
            }
        }
        Ok(held)
    }

    pub(super) fn wait(
        &self,
        session: &Session<'_>,
        duration: Duration,
    ) -> Result<(), &'static str> {
        wait(duration, || self.window.active() && !session.stopping())
            .then_some(())
            .ok_or(INPUT_ERROR)
    }
    pub(super) fn release(&mut self) -> Result<(), &'static str> {
        let mut ok = true;
        for key in self.keys.drain(..).rev() {
            // SAFETY: release using the original controller even on stop/focus loss.
            let id = unsafe { sys::MaaControllerPostKeyUp(self.controller.raw(), key) };
            ok &= self.controller.wait(id).succeeded();
        }
        ok.then_some(()).ok_or(INPUT_ERROR)
    }
}
impl Drop for HeldKeys<'_> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
