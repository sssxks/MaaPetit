use super::program;
use crate::actions::start_game::window_class;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{BOOL, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RECT},
        System::Threading::{
            AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
            PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::WindowsAndMessaging::{
            BringWindowToTop, EnumWindows, GetClientRect, GetForegroundWindow,
            GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow,
            ShowWindow, SW_RESTORE,
        },
    },
};

fn visible() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: EnumWindows calls synchronously with the exclusive Vec pointer below.
        if unsafe { IsWindowVisible(hwnd).as_bool() } {
            unsafe { &mut *(data.0 as *mut Vec<HWND>) }.push(hwnd);
        }
        BOOL(1)
    }
    let mut windows = Vec::<HWND>::new();
    // SAFETY: the stack slot remains valid throughout the enumeration.
    unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM((&mut windows as *mut Vec<HWND>) as isize),
        );
    }
    windows
}

fn area(hwnd: HWND) -> Option<i64> {
    let mut rect = RECT::default();
    // SAFETY: Win32 validates the borrowed handle and receives a live RECT.
    unsafe { GetClientRect(hwnd, &mut rect) }.ok()?;
    (rect.right >= 640 && rect.bottom >= 360).then_some(rect.right as i64 * rect.bottom as i64)
}

pub(super) fn game() -> Option<(HWND, String)> {
    visible().into_iter().find_map(|hwnd| {
        let class = window_class(hwnd)?;
        // SAFETY: minimized windows can temporarily have an empty client area.
        (unsafe { IsIconic(hwnd).as_bool() } || area(hwnd).is_some()).then_some((hwnd, class))
    })
}

fn executable(hwnd: HWND) -> Option<PathBuf> {
    let mut name = vec![0u16; 32768];
    let mut len = name.len() as u32;
    let mut pid = 0;
    // SAFETY: the allocated buffer has len code units, pid is writable, and
    // this function closes its own query handle on both success and error.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
    }
    Some(OsString::from_wide(&name[..len as usize]).into())
}

pub(super) fn launcher(folder: &Path) -> Option<HWND> {
    visible()
        .into_iter()
        .filter_map(|hwnd| {
            let size = area(hwnd)?;
            let path = executable(hwnd)?;
            if !program::is_launcher(&path) {
                return None;
            }
            let path = path.canonicalize().ok()?;
            path.starts_with(folder).then_some((size, hwnd))
        })
        .max_by_key(|(size, _)| *size)
        .map(|(_, hwnd)| hwnd)
}

pub(super) fn alive(hwnd: HWND) -> bool {
    // SAFETY: Win32 checks the borrowed handle.
    unsafe { IsWindow(Some(hwnd)).as_bool() }
}

pub(super) fn foreground(hwnd: HWND) -> bool {
    // SAFETY: no ownership transfer; the window may disappear at any time.
    unsafe { GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() }
}

pub(super) fn focus(hwnd: HWND) -> Result<(), &'static str> {
    if foreground(hwnd) {
        return Ok(());
    }
    // SAFETY: attach only for the foreground transition. Every successful
    // attachment is detached before returning to observation.
    unsafe {
        let current = GetCurrentThreadId();
        let owner = GetWindowThreadProcessId(hwnd, None);
        let foreground = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let attach =
            |id| id != 0 && id != current && AttachThreadInput(current, id, true).as_bool();
        let shared = attach(foreground);
        let target = owner != foreground && attach(owner);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if target {
            let _ = AttachThreadInput(current, owner, false);
        }
        if shared {
            let _ = AttachThreadInput(current, foreground, false);
        }
    }
    let mut stable = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) && alive(hwnd) {
        if foreground(hwnd) {
            if stable.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(150) {
                return Ok(());
            }
        } else {
            stable = None;
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("未能将窗口切换到前台，请检查窗口状态和权限。")
}
