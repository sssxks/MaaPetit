//! Windows pointer operations for construction. A held card must survive
//! several captures before either a deliberate release or recall.
use super::super::{
    input::{self, GameWindow, Session},
    key::{Binding, Button},
    message,
};
use super::{screen::Screen, Result};
use petit_flower::Point;
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT,
        },
        WindowsAndMessaging::{GetClientRect, GetCursorPos, SetCursorPos},
    },
};

pub(super) trait Controls {
    fn log(&self, text: &str);
    fn capture(&self) -> Result<Screen>;
    fn is_main(&self) -> bool;
    fn wait(&self, ms: u64) -> Result<()>;
    fn key(&self, code: u8, ms: u64) -> Result<()>;
    fn move_to(&self, p: Point, ms: u64) -> Result<()>;
    fn click(&self, p: Point) -> Result<()>;
    fn swipe(&self, from: Point, to: Point, ms: u64, end_hold: u64, right: bool) -> Result<()>;
    fn zoom_out(&self) -> Result<()>;
    fn dimensions(&self) -> Point;
    fn cursor(&self) -> Result<Point>;
    fn hold(&self, start: Point) -> Result<Box<dyn Hold + '_>>;
}

pub(super) trait Hold {
    fn recall(&self) -> Result<()>;
    fn release(self: Box<Self>) -> Result<()>;
}

const FOCUS: &str = "请保持游戏在前台并松开鼠标。";

pub(super) struct Desktop<'a> {
    session: &'a Session<'a>,
    node: &'a str,
    window: GameWindow,
    size: Point,
}

impl<'a> Desktop<'a> {
    pub fn new(session: &'a Session<'a>, node: &'a str) -> Result<Self> {
        let (_, window) = session.foreground().ok_or(FOCUS)?;
        let size = client_size(&window)?;
        if ((size.0 as f64 / size.1 as f64) / (16. / 9.) - 1.).abs() > 0.04 {
            return Err("请使用 16:9 游戏窗口运行自动摆阵。".into());
        }
        Ok(Self {
            session,
            node,
            window,
            size,
        })
    }

    fn check(&self) -> Result<()> {
        if !self.window.active()
            || self.session.stopping()
            || client_size(&self.window)? != self.size
        {
            return Err("游戏失焦、窗口尺寸变化或任务已停止。".into());
        }
        Ok(())
    }

    fn position(&self, (x, y): Point) -> Result<()> {
        if !(0..1280).contains(&x) || !(0..720).contains(&y) || !self.window.active() {
            return Err(FOCUS.into());
        }
        let mut p = POINT {
            x: (x * self.size.0 + 640) / 1280,
            y: (y * self.size.1 + 360) / 720,
        };
        // SAFETY: the live game window and writable POINT are used synchronously.
        unsafe {
            if !ClientToScreen(self.window.0, &mut p).as_bool() || SetCursorPos(p.x, p.y).is_err() {
                return Err("无法移动鼠标。".into());
            }
        }
        Ok(())
    }

    fn down(&self, start: Point, button: Button, card: bool) -> Result<Pressed<'_>> {
        self.move_to(start, 60)?;
        let p = self.cursor()?;
        // SAFETY: VK_LBUTTON and VK_RBUTTON are valid virtual key codes.
        let busy = unsafe { GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0 };
        if busy
            || p.0.abs_diff(start.0) > 5
            || p.1.abs_diff(start.1) > 5
            || !self.window.active()
            || !input::mouse(button, true)
        {
            return Err(FOCUS.into());
        }
        Ok(Pressed {
            desktop: self,
            button,
            card,
            down: true,
        })
    }
}

fn client_size(window: &GameWindow) -> Result<Point> {
    let mut r = RECT::default();
    // SAFETY: GetClientRect validates the HWND and writes the local RECT.
    unsafe { GetClientRect(window.0, &mut r) }.map_err(|_| FOCUS)?;
    if r.right <= 0 || r.bottom <= 0 {
        return Err(FOCUS.into());
    }
    Ok((r.right, r.bottom))
}

struct Pressed<'a> {
    desktop: &'a Desktop<'a>,
    button: Button,
    card: bool,
    down: bool,
}

impl Pressed<'_> {
    fn up(&mut self) -> Result<()> {
        if !input::mouse(self.button, false) {
            return Err("未能松开鼠标，请手动核对画面。".into());
        }
        self.down = false;
        Ok(())
    }
}

impl Hold for Pressed<'_> {
    fn recall(&self) -> Result<()> {
        // The normal key guard rejects a stop. During cleanup we still need
        // to recall the card before sending mouse-up to the same window.
        if self.desktop.window.active() {
            if let Some(controller) = self.desktop.session.tasker.controller() {
                // SAFETY: controller is borrowed from this live Maa callback.
                let id = unsafe {
                    maa_framework::sys::MaaControllerPostClickKey(controller.raw(), i32::from(b'R'))
                };
                if controller.wait(id).succeeded() {
                    return Ok(());
                }
            }
        }
        Err("无法收回预览，请核对地图和库存。".into())
    }

    fn release(mut self: Box<Self>) -> Result<()> {
        self.desktop.check()?;
        self.up()
    }
}

impl Drop for Pressed<'_> {
    fn drop(&mut self) {
        if self.down {
            if self.card {
                let _ = self.recall();
            }
            let _ = self.up();
        }
    }
}

impl Controls for Desktop<'_> {
    fn log(&self, text: &str) {
        let text = format!("【自动摆阵】{text}");
        if self.session.stopping() {
            message::write(self.node, &text);
        } else {
            message::notify(self.session.context, self.node, &text);
        }
    }
    fn capture(&self) -> Result<Screen> {
        self.check()?;
        Screen::capture(&self.session.capture().ok_or("无法获取游戏画面。")?)
    }
    fn is_main(&self) -> bool {
        let Some(frame) = self.session.capture().and_then(|frame| frame.masked_uid()) else {
            return false;
        };
        frame
            .ocr([0, 0, frame.width() as i32, frame.height() as i32])
            .is_some_and(|hits| {
                hits.iter().any(|hit| {
                    [
                        "手机",
                        "手機",
                        "背包",
                        "地图",
                        "地圖",
                        "络米足迹",
                        "絡米足跡",
                        "活动中心",
                        "活動中心",
                        "星订单",
                        "星訂單",
                        "小街角",
                        "备忘录",
                        "備忘錄",
                        "相机",
                        "相機",
                    ]
                    .iter()
                    .any(|s| hit.text.contains(s))
                })
            })
    }
    fn wait(&self, ms: u64) -> Result<()> {
        if !self.session.wait(Duration::from_millis(ms)) {
            return Err("已停止摆阵。".into());
        }
        self.check()
    }
    fn key(&self, code: u8, ms: u64) -> Result<()> {
        self.check()?;
        if !self
            .session
            .press(Binding::Key(code), Duration::from_millis(ms))
        {
            return Err("游戏按键未执行。".into());
        }
        Ok(())
    }
    fn move_to(&self, p: Point, ms: u64) -> Result<()> {
        self.check()?;
        self.position(p)?;
        self.wait(ms)
    }
    fn click(&self, p: Point) -> Result<()> {
        let mut held = self.down(p, Button::Left, false)?;
        self.wait(50)?;
        held.up()?;
        self.wait(550)
    }
    fn swipe(&self, from: Point, to: Point, ms: u64, end_hold: u64, right: bool) -> Result<()> {
        let mut held = self.down(
            from,
            if right { Button::Right } else { Button::Left },
            false,
        )?;
        let start = Instant::now();
        let duration = Duration::from_millis(ms);
        while start.elapsed() < duration {
            let t =
                start.elapsed().as_secs_f64().min(duration.as_secs_f64()) / duration.as_secs_f64();
            let blend = |a: i32, b: i32| a + ((b - a) as f64 * t).round() as i32;
            self.position((blend(from.0, to.0), blend(from.1, to.1)))?;
            self.wait(15)?;
        }
        self.move_to(to, end_hold)?;
        held.up()?;
        self.wait(360)
    }
    fn zoom_out(&self) -> Result<()> {
        self.move_to((640, 360), 100)?;
        let tick = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    mouseData: (-120i32) as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    ..Default::default()
                },
            },
        };
        for _ in 0..12 {
            self.check()?;
            // SAFETY: the INPUT union is initialized as mouse data, matching its tag.
            if unsafe { SendInput(&[tick], std::mem::size_of::<INPUT>() as i32) } != 1 {
                return Err("未能拉远镜头。".into());
            }
            self.wait(45)?;
        }
        self.wait(600)
    }
    fn dimensions(&self) -> Point {
        self.size
    }
    fn cursor(&self) -> Result<Point> {
        self.check()?;
        let mut p = POINT::default();
        // SAFETY: these APIs update a valid writable POINT during each call.
        unsafe {
            GetCursorPos(&mut p).map_err(|_| FOCUS)?;
            if !ScreenToClient(self.window.0, &mut p).as_bool() {
                return Err(FOCUS.into());
            }
        }
        Ok((
            (p.x * 1280 + self.size.0 / 2) / self.size.0,
            (p.y * 720 + self.size.1 / 2) / self.size.1,
        ))
    }
    fn hold(&self, start: Point) -> Result<Box<dyn Hold + '_>> {
        let pressed = self.down(start, Button::Left, true)?;
        self.wait(50)?;
        Ok(Box::new(pressed))
    }
}
