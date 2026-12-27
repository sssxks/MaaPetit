use super::{Host, Prompt, Result, Stop};

#[derive(Clone, Copy)]
pub(super) enum Swing {
    Held(f64),
    Taps { hits: u32, interval: f64 },
}

pub(super) struct Chop {
    pub face: &'static str,
    pub facing: bool,
    pub turn: Option<(f64, f64)>,
    pub swing: Swing,
    pub pickup: Option<f64>,
    pub wait: f64,
    pub eat: bool,
}

impl Chop {
    pub(super) fn execute<H: Host>(
        &self,
        h: &H,
        frame: H::Frame,
        eaten: &mut u32,
        mut empty: Option<&mut dyn FnMut(&H::Frame) -> bool>,
    ) -> Result<Option<H::Frame>> {
        let mut confirmed = h.axe(&frame);
        let (frame, n) = h.stamina(frame, self.eat, None)?;
        *eaten += n;
        if n != 0 {
            confirmed = h.axe(&frame);
        }
        if self.facing {
            h.wait(0.06)?;
        } else {
            let (turn, delay) = self.turn.unwrap_or((0.06, 0.12));
            h.hold(self.face, turn)?;
            h.wait(delay)?;
        }
        if !confirmed {
            h.check()?;
            let fresh = h.capture();
            h.equip(Some(fresh.as_ref().unwrap_or(&frame)))?;
        }
        let mut retries = 0;
        let mut recover = |frame, held: bool| -> Result {
            let (after, n) = h.stamina(frame, self.eat, Some(retries))?;
            *eaten += n;
            retries += 1;
            if !h.axe(&after) {
                let fresh = if held {
                    h.wait(0.25)?;
                    h.capture()
                } else {
                    None
                };
                h.equip(Some(fresh.as_ref().unwrap_or(&after)))?;
            }
            let (turn, delay) = if held {
                self.turn.unwrap_or((0.075, 0.14))
            } else {
                (0.075, 0.14)
            };
            h.hold(self.face, turn)?;
            h.wait(delay)
        };
        match self.swing {
            Swing::Held(total) => {
                let mut left = total;
                let mut trail = Vec::new();
                while left > 1e-6 {
                    let mut held = 0.;
                    let low = h.pressed("primary_action", || {
                        while held < left - 1e-6 {
                            let chunk = (left - held).min(0.35);
                            h.wait(chunk)?;
                            held += chunk;
                            let Some(frame) = h.capture() else { continue };
                            if trail.is_empty()
                                && (0.7..=1.9).contains(&held)
                                && empty.as_mut().is_some_and(|probe| probe(&frame))
                            {
                                return Err(Stop::NoTree);
                            }
                            if h.low(&frame) {
                                return Ok(Some(frame));
                            }
                        }
                        Ok(None)
                    });
                    trail.push(format!("{held:.2}"));
                    if matches!(low, Err(Stop::NoTree)) {
                        h.log(&format!(
                            "长按挥斧 {} 秒（没有树，提前结束）。",
                            trail.join(" + ")
                        ))
                    }
                    let Some(frame) = low? else { break };
                    h.log(&format!(
                        "长按挥斧到 {held:.1} 秒时体力不足，先补充体力再继续。"
                    ));
                    recover(frame, true)?;
                    left = total.min(left - held + 0.95);
                }
                h.check()?;
                h.log(&format!(
                    "长按挥斧 {} 秒（设定 {total:.1}）。",
                    trail.join(" + ")
                ));
            }
            Swing::Taps { hits, interval } => {
                let mut done = 0;
                let mut taps = Vec::new();
                while done < hits {
                    let start = h.now();
                    taps.push(start);
                    h.hold("primary_action", 0.06)?;
                    h.wait(0.45f64.min(interval * 0.5))?;
                    if let Some(frame) = h.capture().filter(|f| h.low(f)) {
                        recover(frame, false)?;
                        continue;
                    }
                    let until = |s: f64| {
                        let left = s - (h.now() - start);
                        if left > 0. {
                            h.wait(left)?;
                        }
                        Ok(())
                    };
                    if done == 0 && hits > 1 {
                        if let Some(probe) = empty.as_mut() {
                            until(1.)?;
                            if h.capture().as_ref().is_some_and(probe) {
                                return Err(Stop::NoTree);
                            }
                        }
                    }
                    until(interval)?;
                    done += 1;
                }
                let gaps = taps
                    .windows(2)
                    .map(|t| format!("{:.2}", t[1] - t[0]))
                    .collect::<Vec<_>>()
                    .join("/");
                h.log(&format!(
                    "挥斧 {} 次，实际间隔 {} 秒（设定 {interval:.2}）。",
                    taps.len(),
                    if gaps.is_empty() { "-" } else { &gaps }
                ));
            }
        }
        self.collect(h)
    }

    pub(super) fn collect<H: Host>(&self, h: &H) -> Result<Option<H::Frame>> {
        let pickup = self.pickup.filter(|_| h.pickup_ready());
        let mut delay = if pickup.is_some() { self.wait } else { 0. };
        let mut remaining = (0.72 - delay).max(0.12);
        let deadline = h.now() + delay + remaining;
        let mut holds = 0;
        let mut last = None;
        loop {
            if delay > 0. {
                h.wait(delay)?;
            }
            h.check()?;
            let frame = h.capture();
            if frame.as_ref().is_some_and(|f| h.vitality(f)) {
                return Err(Stop::Vitality);
            }
            let fresh = frame.is_some();
            if fresh {
                last = frame;
            }
            let Some(duration) = pickup else { break };
            if holds == 2 {
                break;
            }
            let prompt = if fresh {
                last.as_ref()
                    .map(|f| h.prompt(f))
                    .unwrap_or(Prompt::Pending)
            } else {
                Prompt::Pending
            };
            h.check()?;
            let action = if holds == 0 { "拾取" } else { "补捡" };
            match prompt {
                Prompt::Other => {
                    h.log(&format!("跳过砍后{action}，当前交互目标不是拾取。"));
                    break;
                }
                Prompt::Pending => {
                    remaining = remaining.min(deadline - h.now());
                    if holds > 0 || remaining <= 0.001 {
                        h.log(&format!("跳过砍后{action}，未识别到有效交互提示。"));
                        break;
                    }
                    delay = remaining.min(0.12);
                    remaining -= delay;
                }
                Prompt::Pick => {
                    h.hold(
                        "interact",
                        if holds == 0 { duration.max(0.20) } else { 0.50 },
                    )?;
                    h.log(&format!("砍后{action}已长按交互键。"));
                    delay = if holds == 0 { 0.14 } else { 0.12 };
                    holds += 1;
                }
            }
        }
        Ok(last)
    }
}
