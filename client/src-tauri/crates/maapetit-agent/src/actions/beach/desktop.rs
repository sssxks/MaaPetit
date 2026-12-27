use super::super::{
    claim::{Point, Screen},
    cv::Cv,
    input::{HeldKeys, HeldMouse, Session},
    journal::Journal,
    key::{self, Binding},
    message,
    start_game::{self, Step},
    viewport::{View, REFERENCE},
    vision::Frame,
};
use super::reward::Reward;
use maapetit_account::SessionEnd;
use serde::Deserialize;
use serde_json::Value;
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq)]
pub(super) enum Stop {
    Stopped,
    Rescan,
    Caught,
    Prompt,
    Lost,
    RouteLost(&'static str),
    Abort(&'static str),
}
impl From<&'static str> for Stop {
    fn from(v: &'static str) -> Self {
        Self::Abort(v)
    }
}
pub(super) type Result<T = ()> = std::result::Result<T, Stop>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Key {
    Forward,
    Back,
    Left,
    Right,
    Primary,
    Wheel,
    Sprint,
    Food,
    Skip,
    Jump,
    Menu,
}
impl Key {
    pub fn name(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Back => "backward",
            Self::Left => "left",
            Self::Right => "right",
            Self::Primary => "primary_action",
            Self::Wheel => "tool_ring",
            Self::Sprint => "sprint",
            Self::Food => "food",
            Self::Skip => "skip",
            Self::Jump => "jump",
            Self::Menu => "menu",
        }
    }
}
#[derive(Default, Deserialize)]
pub(super) struct Network {
    pub enabled: Option<bool>,
    pub max_retries: Option<usize>,
    pub max_wait_seconds: Option<f64>,
    pub window_seconds: Option<f64>,
}
pub(super) trait Host {
    type Image: Screen;
    #[cfg(test)]
    fn detections(&self, _: &Self::Image) -> Option<Vec<super::Detection>> {
        None
    }
    fn now(&self) -> f64;
    fn check(&self) -> Result;
    fn resume(&mut self) -> Result {
        self.check()
    }
    fn wait(&mut self, s: f64) -> Result;
    fn scale(&self) -> f64;
    fn capture(&mut self, cv: &Cv) -> Result<Rc<Self::Image>>;
    fn turn(&mut self, dx: i32, dy: i32) -> Result;
    fn point(&mut self, at: Point, click: bool) -> Result;
    fn alt_click(&mut self, at: Point) -> Result;
    fn set(&mut self, k: Key, down: bool) -> Result;
    fn tap(&mut self, k: Key, s: f64) -> Result<bool>;
    fn release(&mut self);
    fn log(&self, text: &str);
    fn classify(&mut self, frame: &Self::Image, passes: u8) -> Step;
    fn journal(
        &mut self,
        frame: Option<&Self::Image>,
        progress: Option<&Value>,
        event: Option<(Reward, bool)>,
    ) -> Result;
}

enum Held<'a> {
    Mouse(HeldMouse),
    Key(HeldKeys<'a>),
}
pub(super) struct Desktop<'a> {
    session: &'a Session<'a>,
    start: Instant,
    view: View,
    held: [Option<Held<'a>>; 6],
    journal: Journal,
}
impl<'a> Desktop<'a> {
    pub fn new(session: &'a Session<'a>, record: bool) -> Result<Self> {
        Ok(Self {
            session,
            start: Instant::now(),
            view: REFERENCE,
            held: std::array::from_fn(|_| None),
            journal: Journal::new("beachcombing", session.context.task_id(), record)?,
        })
    }
    pub fn finish(mut self, status: SessionEnd, reason: &str) -> Result {
        self.release();
        self.journal.finish(status, reason)?;
        Ok(())
    }
    fn binding(&self, k: Key) -> Result<Binding> {
        let context = self.session.context;
        let b = match k {
            Key::Forward => key::movement_binding(context, b'W'),
            Key::Back => key::movement_binding(context, b'S'),
            Key::Left => key::movement_binding(context, b'A'),
            Key::Right => key::movement_binding(context, b'D'),
            Key::Sprint => key::sprint_binding(context),
            Key::Jump => Some(Binding::Key(32)),
            _ => key::resolve(context, k.name()),
        }
        .ok_or("赶海按键配置无效。")?;
        Ok(if k == Key::Sprint && matches!(b, Binding::Mouse(_)) {
            Binding::Key(160)
        } else {
            b
        })
    }
    fn success(&self, ok: bool) -> Result {
        if ok {
            return Ok(());
        }
        self.check()?;
        Err("赶海操作失败。".into())
    }
}
impl<'a> Host for Desktop<'a> {
    type Image = Frame<'a>;
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
    fn check(&self) -> Result {
        if self.session.stopping() {
            Err(Stop::Stopped)
        } else if self.session.foreground().is_none() {
            Err(Stop::Rescan)
        } else {
            Ok(())
        }
    }
    fn resume(&mut self) -> Result {
        while self.check() == Err(Stop::Rescan) {
            if !self.session.wait(Duration::from_millis(120)) {
                return Err(Stop::Stopped);
            }
        }
        self.check()
    }
    fn wait(&mut self, s: f64) -> Result {
        let end = self.now() + s;
        loop {
            self.check()?;
            let left = end - self.now();
            if left <= 0. {
                return Ok(());
            }
            if !self.session.wait(Duration::from_secs_f64(left.min(0.03))) {
                return Err(Stop::Stopped);
            }
        }
    }
    fn scale(&self) -> f64 {
        self.view.vertical()
    }
    fn capture(&mut self, cv: &Cv) -> Result<Rc<Frame<'a>>> {
        self.check()?;
        let Some(f) = self.session.capture() else {
            self.check()?;
            return Err("赶海截图失败。".into());
        };
        self.view = View::detect(f.bgr(), f.width(), f.height()).ok_or("当前分辨率不支持赶海。")?;
        self.check()?;
        if self.view == REFERENCE && f.width() == 1280 && f.height() == 720 {
            return Ok(Rc::new(f));
        }
        let data = self.view.normalize(cv, f.bgr(), f.width());
        Ok(Rc::new(
            self.session
                .frame_bgr(&data, 1280, 720)
                .ok_or("赶海画面转换失败。")?,
        ))
    }
    fn turn(&mut self, dx: i32, dy: i32) -> Result {
        self.success(self.session.turn(dx, dy))
    }
    fn alt_click(&mut self, at: Point) -> Result {
        let (x, y) = self.view.input(at);
        self.success(self.session.alt_click(x, y))
    }
    fn point(&mut self, at: Point, click: bool) -> Result {
        let (x, y) = self.view.input(at);
        if click {
            return self.success(self.session.click(x, y));
        }
        let (controller, _) = self.session.foreground().ok_or(Stop::Rescan)?;
        // SAFETY: the action owns the live controller through the synchronous wait.
        let job =
            unsafe { maa_framework::sys::MaaControllerPostTouchMove(controller.raw(), 0, x, y, 0) };
        self.success(controller.wait(job).succeeded())
    }
    fn set(&mut self, k: Key, down: bool) -> Result {
        let i = k as usize;
        if i >= self.held.len() {
            return Err("赶海按键不支持长按。".into());
        }
        if down {
            self.check()?;
            if self.held[i].is_none() {
                self.held[i] = Some(match self.binding(k)? {
                    Binding::Mouse(b) => {
                        Held::Mouse(HeldMouse::down(b).ok_or("赶海鼠标按下失败。")?)
                    }
                    b => Held::Key(
                        HeldKeys::begin(self.session, &[b])
                            .map_err(|reason| self.check().err().unwrap_or(Stop::Abort(reason)))?,
                    ),
                });
            }
        } else if let Some(h) = self.held[i].take() {
            match h {
                Held::Mouse(m) => self.success(m.release())?,
                Held::Key(mut keys) => self.success(keys.release().is_ok())?,
            }
        }
        Ok(())
    }
    fn tap(&mut self, k: Key, s: f64) -> Result<bool> {
        self.check()?;
        Ok(self
            .session
            .press(self.binding(k)?, Duration::from_secs_f64(s)))
    }
    fn release(&mut self) {
        for h in &mut self.held {
            *h = None
        }
    }
    fn log(&self, text: &str) {
        message::write("MaaPetit_Beachcombing", text)
    }
    fn classify(&mut self, f: &Self::Image, passes: u8) -> Step {
        start_game::classify(f, true, passes).unwrap_or(Step::Wait)
    }
    fn journal(
        &mut self,
        f: Option<&Self::Image>,
        progress: Option<&Value>,
        event: Option<(Reward, bool)>,
    ) -> Result {
        self.journal
            .beach(f, progress, event.map(|(r, u)| (r.catch(), u)))?;
        Ok(())
    }
}
