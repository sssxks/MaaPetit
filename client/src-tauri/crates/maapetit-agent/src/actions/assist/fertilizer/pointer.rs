//! Sample the primary button while Maa is busy recognizing the panel.
//! The worker only reads Win32 state. It never owns a controller or posts input.
use super::CLOSE;
use crate::actions::{
    input::GameWindow,
    key::{Binding, Button},
};
use std::{
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::KeyboardAndMouse::GetAsyncKeyState,
        WindowsAndMessaging::{GetClientRect, GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON},
    },
};

#[derive(Clone, Copy, Debug)]
pub(super) struct Click {
    pub(super) pressed: Instant,
    pub(super) released: Instant,
    pub(super) started_ms: i64,
}

#[derive(Default)]
pub(super) struct Samples {
    pub(super) held: Option<Instant>,
    pub(super) clicks: Vec<Click>,
}

#[derive(Default)]
struct Pointer {
    previous: Option<bool>,
    samples: Samples,
}

fn inside((x, y): (i32, i32), [l, t, w, h]: [i32; 4]) -> bool {
    (l..l + w).contains(&x) && (t..t + h).contains(&y)
}

impl Pointer {
    fn observe(&mut self, down: bool, point: (i32, i32), now: Instant) -> bool {
        if down && inside(point, CLOSE) {
            return false;
        }
        let over = inside(point, [960, 641, 203, 49]);
        match self.previous.replace(down) {
            Some(false) if down && over => self.samples.held = Some(now),
            Some(true) if !down => {
                if let Some(pressed) = self.samples.held.take().filter(|_| over) {
                    self.samples.clicks.push(Click {
                        pressed,
                        released: now,
                        started_ms: chrono::Utc::now().timestamp_millis(),
                    });
                }
            }
            _ => {}
        }
        true
    }
}

fn size(window: &GameWindow) -> Option<(i32, i32)> {
    let mut r = RECT::default();
    // SAFETY: Win32 validates the borrowed HWND and writes to a local RECT.
    unsafe {
        GetClientRect(window.0, &mut r).ok()?;
    }
    (r.right > 0 && r.bottom > 0).then_some((r.right, r.bottom))
}

fn read(window: &GameWindow, dimensions: (i32, i32), close: i32) -> Option<(bool, (i32, i32))> {
    if !window.active() || size(window)? != dimensions {
        return None;
    }
    let mut p = POINT::default();
    // SAFETY: query valid virtual keys and a writable point in this window's client coordinates.
    let down = unsafe {
        if GetAsyncKeyState(close) < 0 {
            return None;
        }
        GetCursorPos(&mut p).ok()?;
        if !ScreenToClient(window.0, &mut p).as_bool() {
            return None;
        }
        let primary = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            2
        } else {
            1
        };
        GetAsyncKeyState(primary) < 0
    };
    let (w, h) = dimensions;
    Some((down, ((p.x * 1280 + w / 2) / w, (p.y * 720 + h / 2) / h)))
}

pub(super) struct Sampler {
    state: Arc<Mutex<Option<Pointer>>>,
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<()>>,
}

impl Sampler {
    pub(super) fn start(window: &GameWindow, menu: Binding) -> Option<Self> {
        let close = match menu {
            Binding::Key(k) => i32::from(k),
            Binding::Mouse(button) => match button {
                Button::Left => 1,
                Button::Right => 2,
                Button::Middle => 4,
                Button::X1 => 5,
                Button::X2 => 6,
            },
        };
        let dimensions = size(window)?;
        let hwnd = window.0 .0 as usize;
        let state = Arc::new(Mutex::new(Some(Pointer::default())));
        let shared = Arc::clone(&state);
        let (stop, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("fertilizer-click".into())
            .spawn(move || {
                let window = GameWindow(HWND(hwnd as _));
                loop {
                    let reading = read(&window, dimensions, close);
                    {
                        let Ok(mut guard) = shared.lock() else { return };
                        let valid = reading.is_some_and(|(down, p)| {
                            guard
                                .as_mut()
                                .is_some_and(|pointer| pointer.observe(down, p, Instant::now()))
                        });
                        if !valid {
                            *guard = None;
                            return;
                        }
                    }
                    if !matches!(
                        rx.recv_timeout(Duration::from_millis(10)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self {
            state,
            stop,
            worker: Some(worker),
        })
    }

    pub(super) fn take(&self) -> Option<Samples> {
        let mut state = self.state.lock().ok()?;
        let samples = &mut state.as_mut()?.samples;
        Some(Samples {
            held: samples.held,
            clicks: std::mem::take(&mut samples.clicks),
        })
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_both_edges_inside_the_button() {
        let now = Instant::now();
        let inside = (1050, 665);
        let outside = (600, 260);
        for (press, release, expected) in [
            (inside, inside, 1),
            (outside, inside, 0),
            (inside, outside, 0),
        ] {
            let mut p = Pointer::default();
            assert!(p.observe(false, inside, now));
            assert!(p.observe(true, press, now));
            assert!(p.observe(false, release, now));
            assert_eq!(p.samples.clicks.len(), expected);
        }
        let mut p = Pointer::default();
        assert!(p.observe(true, inside, now));
        assert!(p.observe(false, inside, now));
        assert!(p.samples.clicks.is_empty());
        assert!(!p.observe(true, (1220, 40), now));
    }
}
