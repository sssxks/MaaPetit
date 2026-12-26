use super::{
    capture,
    layout::{self, Probe},
    seconds, wait, History, Result, Session, FOCUS,
};
use crate::actions::{
    input::GameWindow,
    key::{self, Binding},
};
use maa_framework::{controller::ControllerRef, sys};
use serde::Deserialize;
use serde_json::json;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
pub(super) struct Prompt {
    text: String,
    roi: Option<[i32; 4]>,
}

#[derive(Deserialize)]
pub(super) struct Until {
    keys: Vec<String>,
    recognize: Prompt,
    interval_s: Option<f64>,
    timeout_s: f64,
    on_match: Option<Press>,
}

#[derive(Deserialize)]
pub(super) struct Press {
    action: String,
    post_delay: Option<f64>,
    seconds: Option<f64>,
}

#[derive(Deserialize)]
pub(super) struct Checks {
    pub(super) catalog_check: Option<bool>,
}

#[derive(Deserialize)]
pub(super) struct Recognition {
    mode: String,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Step {
    Gate {
        gate: Prompt,
        interval_s: Option<f64>,
        duration_s: Option<f64>,
    },
    Until {
        hold_until: Until,
    },
    Probe {
        shop_probe: Probe,
    },
    Publish {
        publish_shop_items: Checks,
    },
    Sample {
        start_recognize: Recognition,
        interval_s: Option<f64>,
    },
    Wait {
        wait: f64,
    },
    Keys {
        keys: Vec<String>,
        seconds: Option<f64>,
        post_delay: Option<f64>,
    },
    Press(Press),
}

const KEY_ERROR: &str = "移动按键配置无效。";
struct Held<'a> {
    controller: ControllerRef<'a>,
    window: GameWindow,
    keys: Vec<i32>,
}

impl<'a> Held<'a> {
    fn begin(session: &'a Session<'_>, bindings: &[Binding]) -> Result<Self> {
        let (controller, window) = session.foreground().ok_or(FOCUS)?;
        let mut held = Self {
            controller,
            window,
            keys: vec![],
        };
        for binding in bindings {
            let Binding::Key(key) = binding else {
                return Err(KEY_ERROR);
            };
            if !held.window.active() || session.stopping() {
                return Err(FOCUS);
            }
            let key = i32::from(*key);
            if held.keys.contains(&key) {
                return Err(KEY_ERROR);
            }
            held.keys.push(key);
            // SAFETY: this guard borrows the callback's controller and records
            // every pending down before submitting it so Drop also handles failures.
            let id = unsafe { sys::MaaControllerPostKeyDown(held.controller.raw(), key) };
            if !held.controller.wait(id).succeeded() {
                return Err(FOCUS);
            }
        }
        Ok(held)
    }

    fn release(&mut self) -> Result<()> {
        let mut ok = true;
        for key in self.keys.drain(..).rev() {
            // SAFETY: release using the original controller even on stop/focus loss.
            let id = unsafe { sys::MaaControllerPostKeyUp(self.controller.raw(), key) };
            ok &= self.controller.wait(id).succeeded();
        }
        ok.then_some(()).ok_or(FOCUS)
    }
}
impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

fn bindings(session: &Session<'_>, keys: &[String]) -> Result<Vec<Binding>> {
    if keys.is_empty() {
        return Err(KEY_ERROR);
    }
    keys.iter()
        .map(|name| key::resolve(session.context, name).ok_or(KEY_ERROR))
        .collect()
}

fn interval(v: Option<f64>) -> Result<Duration> {
    Ok(seconds(v.unwrap_or(1.))?.max(Duration::from_millis(50)))
}

fn poll(
    session: &Session<'_>,
    timeout: Duration,
    period: Duration,
    mut sample: impl FnMut() -> Result<bool>,
) -> Result<bool> {
    let end = Instant::now() + timeout;
    loop {
        let next = Instant::now() + period;
        if sample()? {
            return Ok(true);
        }
        if Instant::now() >= end {
            return Ok(false);
        }
        wait(
            session,
            next.min(end).saturating_duration_since(Instant::now()),
        )?;
        if Instant::now() >= end {
            return Ok(false);
        }
    }
}

impl Prompt {
    fn detect(&self, session: &Session<'_>, timeout: Duration, period: Duration) -> Result<bool> {
        let expected = layout::compact(&self.text);
        if expected.is_empty() {
            return Err("缺少预期的商店提示。");
        }
        poll(session, timeout, period, || {
            // A read-only gate may examine an unbound replay controller.
            // All input, including the first subsequent tap, checks foreground.
            let frame = session.capture().ok_or("无法读取商店画面。")?;
            if (frame.width(), frame.height()) != (1280, 720) {
                return Err("商店扫描需要 1280×720 的识别画面。");
            }
            let image = frame.masked_uid().ok_or("无法遮挡 UID。")?;
            let hits = image
                .ocr(self.roi.unwrap_or([0, 0, 1280, 720]))
                .ok_or("无法读取商店提示。")?;
            let words: String = hits
                .into_iter()
                .map(|hit| layout::compact(&hit.text))
                .collect();
            Ok(words.contains(&expected))
        })
    }
}

#[derive(Default)]
pub(super) struct Scan {
    pub(super) names: Vec<String>,
    period: Option<Duration>,
}

impl Scan {
    fn remember(&mut self, name: String) {
        if !self.names.contains(&name) {
            self.names.push(name);
        }
    }
    fn keys(
        &mut self,
        session: &Session<'_>,
        names: &[String],
        duration: Option<f64>,
        delay: Option<f64>,
    ) -> Result<()> {
        let time = seconds(duration.unwrap_or(0.))?;
        let delay = seconds(delay.unwrap_or(0.))?;
        let keys = bindings(session, names)?;
        if time.is_zero() {
            for key in keys {
                if !session.press(key, Duration::ZERO) {
                    return Err(FOCUS);
                }
                wait(session, delay)?;
            }
            return Ok(());
        }
        let mut held = Held::begin(session, &keys)?;
        if let Some(period) = self.period {
            poll(session, time, period, || {
                if let Some(name) = layout::recognize(&capture(session)?)?.name {
                    self.remember(name);
                }
                Ok(false)
            })?;
        } else {
            wait(session, time)?;
        }
        held.release()
    }
    fn press(&mut self, session: &Session<'_>, p: &Press) -> Result<()> {
        self.keys(
            session,
            std::slice::from_ref(&p.action),
            p.seconds,
            p.post_delay,
        )
    }

    pub(super) fn walk(
        &mut self,
        session: &Session<'_>,
        history: &History,
        steps: &[Step],
    ) -> Result<()> {
        for step in steps {
            if session.stopping() {
                return Err(FOCUS);
            }
            match step {
                Step::Gate {
                    gate,
                    interval_s,
                    duration_s,
                } => {
                    let matched = gate.detect(
                        session,
                        seconds(duration_s.unwrap_or(0.))?,
                        interval(*interval_s)?,
                    )?;
                    history.add(json!({"gate":gate.text,"matched":matched}));
                    if !matched {
                        return Err("未识别到商店入口提示。");
                    }
                }
                Step::Until { hold_until: u } => {
                    let mut held = Held::begin(session, &bindings(session, &u.keys)?)?;
                    let matched = u.recognize.detect(
                        session,
                        seconds(u.timeout_s)?,
                        interval(u.interval_s)?,
                    )?;
                    held.release()?;
                    if !matched {
                        return Err("未识别到打开货柜提示。");
                    }
                    self.period = None;
                    if let Some(p) = &u.on_match {
                        self.press(session, p)?;
                    }
                }
                Step::Wait { wait: delay } => wait(session, seconds(*delay)?)?,
                Step::Keys {
                    keys,
                    seconds,
                    post_delay,
                } => self.keys(session, keys, *seconds, *post_delay)?,
                Step::Press(p) => self.press(session, p)?,
                Step::Sample {
                    start_recognize,
                    interval_s,
                } => {
                    if start_recognize.mode != "shop_item" {
                        return Err("商品识别模式无效。");
                    }
                    self.period = Some(interval(*interval_s)?);
                }
                Step::Probe { shop_probe } => {
                    shop_probe.run(session, history, |name| self.remember(name))?
                }
                Step::Publish { .. } => return Err("发布步骤必须位于扫描末尾。"),
            }
        }
        Ok(())
    }
}
