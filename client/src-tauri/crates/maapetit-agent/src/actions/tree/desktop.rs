use super::super::{
    assist,
    input::{HeldKeys, HeldMouse, Session},
    key::{self, Binding},
    message,
    vision::Frame,
    zh,
};
use super::{
    axe::{self, Axe},
    food::Food,
    pickup::Pickup,
    Host, Prompt, Result, Stop,
};
use std::{
    cell::Cell,
    path::Path,
    time::{Duration, Instant},
};

pub(super) struct Desktop<'a> {
    pub(super) session: &'a Session<'a>,
    pub(super) view: Cell<super::view::View>,
    pub(super) network: super::guard::Network,
    start: Instant,
    axe: Axe,
    pickup: Option<Pickup>,
    pub(super) food: Food,
    pub(super) grace: Cell<f64>,
}

fn success(ok: bool) -> Result {
    ok.then_some(()).ok_or(Stop::Stopped)
}

pub(super) fn contains(f: &Frame<'_>, roi: [i32; 4], words: &[&str]) -> bool {
    f.ocr(roi).is_some_and(|hits| {
        hits.iter().any(|h| {
            let s = zh::normalize(&h.text).to_lowercase();
            words.iter().any(|word| s.contains(word))
        })
    })
}

impl<'a> Desktop<'a> {
    pub(super) fn new(session: &'a Session<'a>) -> Option<Self> {
        let root = Path::new("resource/image");
        Some(Self {
            session,
            view: Cell::new(super::view::View::STANDARD),
            network: super::guard::Network::load(session),
            start: Instant::now(),
            axe: Axe::load(root)?,
            pickup: Pickup::load(&root.join("exploration")),
            food: Food::load(&root.join("exploration"))?,
            grace: Cell::new(0.),
        })
    }

    pub(super) fn binding(&self, key: &str) -> Result<Binding> {
        key::resolve(self.session.context, key).ok_or(Stop::Blocked)
    }
    fn wheel(&self) -> Option<(i32, i32)> {
        let f = self.capture()?;
        self.axe.slot(f.bgr()).or_else(|| {
            contains(&f, [1035, 40, 235, 110], &["工具焕新", "工具换新"]).then_some((784, 444))
        })
    }
    fn select(&self, (x, y): (i32, i32)) -> Result {
        for (gain, delay) in [(1., 0.15), (1.4, 0.12)] {
            let shift = |v: i32| (f64::from(v) * gain).round_ties_even() as i32;
            success(self.session.turn(shift(x - 640), shift(y - 360)))?;
            self.wait(delay)?;
            if self.capture().is_some_and(|f| {
                axe::highlighted(f.bgr(), (x, y))
                    || contains(&f, [x - 75, y - 95, 150, 68], &["斧头", "斧子", "伐木斧"])
            }) {
                return Ok(());
            }
        }
        let (controller, _) = self.session.foreground().ok_or(Stop::Stopped)?;
        let (x, y) = self.view.get().raw((x, y));
        // SAFETY: the foreground controller stays borrowed through completion of this move.
        let id =
            unsafe { maa_framework::sys::MaaControllerPostTouchMove(controller.raw(), 0, x, y, 0) };
        success(controller.wait(id).succeeded())?;
        self.wait(0.14)
    }
    pub(super) fn idle(&self, f: &Frame<'_>) -> bool {
        self.axe.visible(f)
    }
}

impl<'a> Host for Desktop<'a> {
    type Frame = Frame<'a>;
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
    fn check(&self) -> Result {
        success(self.session.foreground().is_some())
    }
    fn wait(&self, s: f64) -> Result {
        let duration = Duration::try_from_secs_f64(s).map_err(|_| Stop::Blocked)?;
        let (_, window) = self.session.foreground().ok_or(Stop::Stopped)?;
        let start = Instant::now();
        while let Some(left) = duration.checked_sub(start.elapsed()) {
            success(window.active() && self.session.wait(left.min(Duration::from_millis(30))))?;
        }
        success(window.active() && !self.session.stopping())
    }
    fn hold(&self, k: &str, s: f64) -> Result {
        success(self.session.press(
            self.binding(k)?,
            Duration::try_from_secs_f64(s).map_err(|_| Stop::Blocked)?,
        ))
    }
    fn pressed<T>(&self, k: &str, body: impl FnOnce() -> Result<T>) -> Result<T> {
        self.check()?;
        match self.binding(k)? {
            Binding::Mouse(b) => {
                let guard = HeldMouse::down(b).ok_or(Stop::Stopped)?;
                let out = body();
                success(guard.release())?;
                out
            }
            binding => {
                let mut guard =
                    HeldKeys::begin(self.session, &[binding]).map_err(|_| Stop::Stopped)?;
                let out = body();
                guard.release().map_err(|_| Stop::Stopped)?;
                out
            }
        }
    }
    fn turn(&self, dx: i32, dy: i32) -> Result {
        success(self.session.turn(dx, dy))
    }
    fn pitch(&self, u: f64) -> Result {
        self.lock_pitch(u)
    }
    fn pixels<'f>(&self, f: &'f Self::Frame) -> Option<&'f [u8]> {
        Some(f.bgr())
    }
    fn patrol_frame(&self, low: bool) -> Result<Option<Frame<'a>>> {
        self.guarded(low)
    }
    fn capture(&self) -> Option<Frame<'a>> {
        let f = self.session.capture()?;
        let view = super::view::View::parse(f.bgr(), f.width(), f.height())?;
        self.view.set(view);
        if f.width() == 1280 {
            return Some(f);
        }
        let data = view.normalize(f.bgr(), f.width())?;
        self.session.frame_bgr(&data, 1280, 720)
    }
    fn log(&self, text: &str) {
        message::write("MaaPetit_TreeChopping", text)
    }
    fn count(&self, n: u32, unit: &str) {
        let event =
            serde_json::json!({"task":self.session.context.task_id(),"unit":unit,"count":n});
        use std::io::Write;
        let _ = writeln!(
            std::io::stdout().lock(),
            "__MAAPETIT_TREE_COUNT_V1__{event}"
        );
    }
    fn axe(&self, f: &Frame<'a>) -> bool {
        self.axe.equipped(f)
    }
    fn equip(&self, f: Option<&Frame<'a>>) -> Result {
        if f.is_some_and(|f| self.axe(f))
            || f.is_none() && self.capture().is_some_and(|f| self.axe(&f))
        {
            return Ok(());
        }
        for _ in 0..2 {
            self.wait(0.15)?;
            if self.capture().is_some_and(|f| self.axe(&f)) {
                return Ok(());
            }
        }
        for attempt in 0..3 {
            let slot = self.pressed("tool_ring", || {
                self.wait(0.28)?;
                let mut slot = self.wheel();
                if slot.is_none() {
                    self.wait(0.22)?;
                    slot = self.wheel();
                }
                if let Some(point) = slot {
                    self.select(point)?;
                }
                Ok(slot)
            })?;
            let Some((x, y)) = slot else {
                if attempt < 2 {
                    self.wait(0.18)?;
                    if self.capture().is_some_and(|f| self.axe(&f)) {
                        return Ok(());
                    }
                }
                continue;
            };
            self.wait(0.42)?;
            let mut frame = self.capture();
            let opened = |f: &Frame<'a>| {
                contains(f, [1035, 40, 235, 110], &["工具焕新", "工具换新"])
                    || self.axe.slot(f.bgr()).is_some()
            };
            if frame.as_ref().is_some_and(opened) {
                let (cx, cy) = self.view.get().raw((x, y));
                success(self.session.click(cx, cy))?;
                self.wait(0.42)?;
                frame = self.capture();
                if frame.as_ref().is_some_and(opened) {
                    self.hold("tool_ring", 0.)?;
                    self.wait(0.25)?;
                    frame = self.capture();
                }
            }
            if !frame.as_ref().is_some_and(|f| self.axe(f)) {
                if attempt == 2 {
                    break;
                }
                self.wait(0.22)?;
                if !self.capture().is_some_and(|f| self.axe(&f)) {
                    continue;
                }
            }
            self.log("检测到当前未手持斧头，已自动通过工具轮盘切换为斧头。");
            return Ok(());
        }
        self.log("未能自动切换为斧头，请确认工具轮盘中已有斧头或手动手持斧头后重试。");
        Err(Stop::AxeLost)
    }
    fn walking(&self) -> Result {
        if self
            .capture()
            .is_some_and(|f| assist::running(f.bgr()) == Some(true))
        {
            self.hold("toggle_run", 0.04)?;
            self.wait(0.08)?;
        }
        Ok(())
    }
    fn vitality(&self, f: &Frame<'a>) -> bool {
        contains(f, [260, 110, 760, 250], &["联机生机值已耗尽"])
    }
    fn low(&self, f: &Frame<'a>) -> bool {
        self.food.low(f, self.now() >= self.grace.get())
    }
    fn stamina(
        &self,
        f: Frame<'a>,
        enabled: bool,
        attempt: Option<u32>,
    ) -> Result<(Frame<'a>, u32)> {
        self.ensure_food(f, enabled, attempt)
    }
    fn prompt(&self, f: &Frame<'a>) -> Prompt {
        self.pickup.as_ref().map_or(Prompt::Pending, |p| p.probe(f))
    }
    fn pickup_ready(&self) -> bool {
        self.pickup.is_some()
    }
}
