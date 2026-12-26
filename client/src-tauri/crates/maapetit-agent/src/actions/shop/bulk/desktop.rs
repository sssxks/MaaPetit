use super::{
    cv::{Cv, LINEAR},
    flow::Shop,
    icons::Icons,
    network::Guard,
    pixels::Pixels,
    policy::{Hit, Order},
    reward::Rewards,
    runtime::{Host, Result, Screen, Stop},
    viewport::{View, REFERENCE},
    Point, Roi,
};
use crate::actions::{
    input::{self, Session},
    key::{self, Button},
    message,
    vision::Frame,
};
use maa_framework::{context::Context, custom::ActionArgs, sys};
use serde_json::Value;
use std::{
    cell::{Cell, OnceCell},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

struct Desktop<'a> {
    session: &'a Session<'a>,
    node: &'a str,
    start: Instant,
    cv: Rc<Cv>,
    view: Cell<View>,
}
struct Capture<'a> {
    session: &'a Session<'a>,
    image: Frame<'a>,
    expanded: OnceCell<Option<Frame<'a>>>,
    cv: Rc<Cv>,
    view: View,
}
impl Screen for Capture<'_> {
    fn pixels(&self) -> Pixels<'_> {
        let mut pixels = Pixels::new(self.image.bgr());
        pixels.view = self.view;
        pixels
    }
    fn read(&self, roi: Roi) -> Result<Vec<Hit>> {
        // Restore the natural width for OCR only. Multiple searches of the
        // same capture share the expanded BGR buffer.
        let wide = self.view.horizontal() < 0.999;
        let hits = if wide {
            let expanded = self
                .expanded
                .get_or_init(|| {
                    let width = self.view.ocr_width();
                    let data =
                        self.cv
                            .resize(self.image.bgr(), 1280, 3, (width as usize, 720), LINEAR);
                    self.session.frame_bgr(&data, width, 720)
                })
                .as_ref()
                .ok_or(Stop::Ocr)?;
            expanded.ocr(self.view.expand(roi))
        } else {
            self.image.ocr(roi)
        }
        .ok_or(Stop::Ocr)?;
        Ok(hits
            .into_iter()
            .filter_map(|hit| {
                let r = hit.rect;
                let rect = [r.x, r.y, r.width, r.height];
                let rect = if wide { self.view.restore(rect) } else { rect };
                (!hit.text.trim().is_empty() && r.width > 0 && r.height > 0)
                    .then(|| Hit::new(&hit.text, rect, hit.score))
            })
            .collect())
    }
}
impl<'a> Host for Desktop<'a> {
    type Frame = Capture<'a>;
    fn capture(&self) -> Result<Self::Frame> {
        self.check()?;
        let f = self.session.capture().ok_or(Stop::Capture)?;
        self.check()?;
        let view = View::detect(f.bgr(), f.width(), f.height()).ok_or(Stop::Capture)?;
        let image = if (f.width(), f.height()) == (1280, 720) {
            f
        } else {
            let bytes = view.normalize(&self.cv, f.bgr(), f.width());
            self.session
                .frame_bgr(&bytes, 1280, 720)
                .ok_or(Stop::Capture)?
        };
        self.view.set(view);
        Ok(Capture {
            session: self.session,
            image,
            view,
            cv: self.cv.clone(),
            expanded: OnceCell::new(),
        })
    }
    fn now(&self) -> Duration {
        self.start.elapsed()
    }
    fn check(&self) -> Result {
        if self.session.stopping() {
            return Err(Stop::Manual);
        }
        self.session.foreground().map(|_| ()).ok_or(Stop::Input)
    }
    fn log(&self, text: &str) {
        if self.session.stopping() {
            message::write(self.node, text)
        } else {
            message::notify(self.session.context, self.node, text)
        }
    }
    fn sleep(&self, ms: u64) -> Result {
        super::super::wait(self.session, Duration::from_millis(ms)).map_err(|_| Stop::Input)
    }
    fn press(&self, (x, y): Point, delay: u64, alt: bool) -> Result {
        self.check()?;
        if !(0..1280).contains(&x) || !(0..720).contains(&y) {
            return Err(Stop::Input);
        }
        let (x, y) = self.view.get().input((x, y));
        let ok = if alt {
            self.session.alt_click(x, y)
        } else {
            self.session.click(x, y)
        };
        if !ok {
            return Err(Stop::Input);
        }
        self.sleep(delay)
    }
    fn scroll(&self, amount: i32) -> Result {
        let (controller, window) = self.session.foreground().ok_or(Stop::Input)?;
        let (x, y) = self.view.get().input((640, 380));
        // SAFETY: the controller is borrowed throughout the synchronous callback.
        let hover = unsafe { sys::MaaControllerPostTouchMove(controller.raw(), 0, x, y, 0) };
        if !controller.wait(hover).succeeded() {
            return Err(Stop::Input);
        }
        self.sleep(30)?;
        for i in 0..(3 * amount.abs()).clamp(1, 12) {
            if i > 0 {
                self.sleep(25)?
            }
            self.check()?;
            if !window.active() {
                return Err(Stop::Input);
            }
            // SAFETY: wheel displacement is per tick, on the live controller.
            let step = unsafe { sys::MaaControllerPostScroll(controller.raw(), 0, 240 * amount) };
            if !controller.wait(step).succeeded() {
                return Err(Stop::Input);
            }
        }
        self.sleep(450)
    }
    fn drag(&self, (x, y): Point, (end, _): Point) -> Result {
        let (controller, window) = self.session.foreground().ok_or(Stop::Input)?;
        let (end, _) = self.view.get().input((end, y));
        let (x, y) = self.view.get().input((x, y));
        let move_to = |x| {
            self.check()?;
            if !window.active() {
                return Err(Stop::Input);
            }
            // SAFETY: the horizontal slider endpoints come from the current panel.
            let job = unsafe { sys::MaaControllerPostTouchMove(controller.raw(), 0, x, y, 0) };
            controller
                .wait(job)
                .succeeded()
                .then_some(())
                .ok_or(Stop::Input)
        };
        move_to(x)?;
        self.sleep(15)?;
        self.check()?;
        // SAFETY: this down attempt is balanced below even if waiting fails.
        let down = unsafe { sys::MaaControllerPostTouchDown(controller.raw(), 0, x, y, 0) };
        let dragged = (|| {
            if !controller.wait(down).succeeded() {
                return Err(Stop::Input);
            }
            self.sleep(15)?;
            let prime = super::round(x as f64 + (0.1 * (end - x) as f64).min(14.));
            move_to(prime)?;
            self.sleep(14)?;
            let start = Instant::now();
            let duration = Duration::from_millis(160);
            let mut last = prime;
            loop {
                self.check()?;
                let elapsed = start.elapsed().min(duration);
                let t = elapsed.as_secs_f64() / duration.as_secs_f64();
                let next =
                    super::round(prime as f64 + (end - prime) as f64 * (1. - (1. - t).powi(3)));
                if next != last || elapsed == duration {
                    move_to(next)?;
                    last = next
                }
                if elapsed == duration {
                    break;
                }
                super::super::wait(
                    self.session,
                    Duration::from_millis(14).min(duration.saturating_sub(start.elapsed())),
                )
                .map_err(|_| Stop::Input)?;
            }
            let until = Instant::now() + Duration::from_millis(120);
            while Instant::now() < until {
                super::super::wait(
                    self.session,
                    Duration::from_millis(25).min(until.saturating_duration_since(Instant::now())),
                )
                .map_err(|_| Stop::Input)?;
            }
            Ok(())
        })();
        // SAFETY: release contact zero even on stop or focus loss.
        let up = unsafe { sys::MaaControllerPostTouchUp(controller.raw(), 0) };
        if !controller.wait(up).succeeded() {
            input::mouse(Button::Left, false);
            return Err(Stop::Input);
        }
        dragged?;
        self.sleep(150)
    }
}

pub(in crate::actions) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    let raw = if args.param.is_empty() {
        "{}"
    } else {
        args.param
    };
    let Ok(params @ (Value::Object(_) | Value::Null)) = serde_json::from_str::<Value>(raw) else {
        message::notify(context, args.node_name, "商店批量购买参数必须是对象。");
        return false;
    };
    let root = Path::new("resource/image");
    let Some(icons) = Icons::load(root) else {
        message::notify(
            context,
            args.node_name,
            &format!(
                "{}（{}）。",
                Stop::Templates.description(),
                Stop::Templates.code()
            ),
        );
        return false;
    };
    let global = key::settings::<Value>(context, "MaaPetit_NetworkReconnect").unwrap_or_default();
    let order = Order::parse(&params);
    input::run(context, |session| {
        let host = Desktop {
            session,
            node: args.node_name,
            start: Instant::now(),
            cv: icons.cv.clone(),
            view: Cell::new(REFERENCE),
        };
        let mut shop = Shop {
            host: &host,
            icons,
            rewards: Rewards::load(root),
            network: Guard::new(&global, &params),
        };
        let outcome = shop.run(&order);
        outcome.result.is_ok()
            && order
                .items
                .iter()
                .all(|&k| outcome.counts[k as usize] == order.loops)
    })
}
