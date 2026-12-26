use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};

use maa_framework::{context::Context, custom::ActionArgs};
use serde::Deserialize;
use windows::Win32::{
    Foundation::{HANDLE, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM},
    System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    },
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, WM_CLOSE},
};

use super::{input, message};

#[derive(Deserialize)]
struct Options {
    force_kill: bool,
    graceful_wait: f64,
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    let Ok(options) = serde_json::from_str::<Options>(args.param) else {
        message::notify(context, args.node_name, "关闭游戏参数无效。");
        return false;
    };
    input::run(context, |session| {
        let result = close(session, options);
        if !session.tasker.stopping() {
            message::notify(
                context,
                args.node_name,
                match result {
                    Ok(text) | Err(text) => text,
                },
            );
        }
        result.is_ok()
    })
}

fn close(session: &input::Session<'_>, options: Options) -> Result<&'static str, &'static str> {
    let controller = session.tasker.controller().ok_or("未连接控制器。")?;
    let window =
        input::GameWindow::connected(&controller).ok_or("未能确认游戏窗口，已取消关闭。")?;
    let pid = || {
        let mut id = 0;
        // SAFETY: the OS validates the HWND and id is writable for the call.
        unsafe { GetWindowThreadProcessId(window.0, Some(&mut id)) };
        id
    };
    let owner = pid();
    if owner == 0 {
        return Ok("游戏窗口已关闭。");
    }

    // Pin the original process through the whole wait. Never re-open a recycled PID.
    let mut rights = PROCESS_SYNCHRONIZE;
    if options.force_kill {
        rights |= PROCESS_TERMINATE;
    }
    // SAFETY: non-inheritable handle, transferred into OwnedHandle exactly once.
    let process = unsafe {
        let handle =
            OpenProcess(rights, false, owner).map_err(|_| "无法访问游戏进程，请检查权限。")?;
        OwnedHandle::from_raw_handle(handle.0)
    };
    let handle = HANDLE(process.as_raw_handle());
    if input::GameWindow::connected(&controller).is_none_or(|w| w.0 != window.0)
        || pid() != owner
        || session.tasker.stopping()
    {
        return Err("游戏窗口已变化或任务已停止，已取消关闭。");
    }
    // SAFETY: WM_CLOSE carries no pointers and is posted to the verified game HWND.
    unsafe { PostMessageW(Some(window.0), WM_CLOSE, WPARAM(0), LPARAM(0)) }
        .map_err(|_| "无法发送关闭请求。")?;

    let deadline = Instant::now() + Duration::from_secs_f64(options.graceful_wait.clamp(1.0, 20.0));
    loop {
        if session.tasker.stopping() {
            return Err("任务已停止。");
        }
        // SAFETY: process owns a live handle with SYNCHRONIZE access.
        match unsafe { WaitForSingleObject(handle, 50) } {
            WAIT_OBJECT_0 => return Ok("已正常关闭《星布谷地》。"),
            WAIT_TIMEOUT if Instant::now() < deadline => continue,
            WAIT_TIMEOUT => break,
            _ => return Err("等待游戏退出失败。"),
        }
    }
    if !options.force_kill {
        return Ok("已发送关闭请求，但游戏尚未退出。");
    }
    if session.tasker.stopping() {
        return Err("任务已停止。");
    }
    // SAFETY: this handle was opened with PROCESS_TERMINATE for this mode.
    unsafe {
        TerminateProcess(handle, 0).map_err(|_| "未能结束游戏进程。")?;
        if WaitForSingleObject(handle, 3000) != WAIT_OBJECT_0 {
            return Err("未能确认游戏进程退出。");
        }
    }
    Ok("已关闭《星布谷地》。")
}
