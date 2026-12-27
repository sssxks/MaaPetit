use super::super::{
    assist::{self, DialogueState},
    claim::Screen,
    cv::LINEAR,
    start_game::Step,
    tree::network_modal,
};
use super::{
    desktop::{Host, Key, Result, Stop},
    overlay,
    runtime::{Image, Run},
};
pub(super) const BLOCKED: &str = "检测到地图、对话或弹窗遮挡，已停止赶海。";
const LOW: &str = "力气不足，未开启自动进食、快捷栏未配置食物或进食后未能确认力气恢复。";

fn percentile(values: &mut [u8], q: f64) -> f64 {
    let x = (values.len() - 1) as f64 * q;
    let (_, a, tail) = values.select_nth_unstable(x as usize);
    let first = *a as f64;
    if x.fract() == 0. {
        first
    } else {
        first + (*tail.iter().min().unwrap() as f64 - first) * x.fract()
    }
}
fn low_text(text: &str) -> bool {
    [
        "没有力气时无法使用工具",
        "out of strength",
        "スタミナがないときは道具が使えません",
        "スタミナがない時は道具が使えません",
    ]
    .iter()
    .any(|s| text.contains(s))
}
fn center(f: &impl Screen) -> Result<String> {
    Ok(f.read([260, 110, 760, 250])?
        .iter()
        .map(|h| h.text.to_lowercase())
        .collect::<Vec<_>>()
        .join(" "))
}
impl<H: Host> Run<H> {
    pub fn tab(&self, f: &Image<H>) -> bool {
        if let Some(tackle) = &self.tackle {
            return tackle.tab(f.pixels());
        }
        f.locate("fishing/tool_tab.png", [1160, 535, 110, 95], 0.75)
            .is_some()
            || f.locate("fishing/tool_tab.png", [1160, 535, 110, 125], 0.75)
                .is_some()
    }
    pub fn idle(&mut self, f: &Image<H>) -> Result<bool> {
        Ok(!self.blocked(f)?
            && (self.tab(f) || self.food.key(f.pixels().as_chunks::<3>().0).is_some()))
    }
    pub fn blocked(&mut self, f: &Image<H>) -> Result<bool> {
        if overlay::map(&self.cv, f.pixels()) {
            return Ok(true);
        }
        let s = self.bubble(f);
        if s != DialogueState::None {
            if self.results.pending.is_empty() && self.results.showcase.is_none() {
                self.dialogue_result(f, s)?;
            }
            return Ok(true);
        }
        if assist::incoming_call(f.pixels().as_chunks::<3>().0) {
            return Ok(true);
        }
        let Some(cue) = overlay::cue(f.pixels()) else {
            self.popup = None;
            return Ok(false);
        };
        if self.popup == Some(cue) && self.now() < self.next_popup {
            return Ok(false);
        }
        let now = self.now();
        if overlay::confirm(f.as_ref(), cue)? {
            return Ok(true);
        }
        self.popup = Some(cue);
        self.next_popup = now + 1.5;
        Ok(false)
    }
    pub fn reconnect(&mut self, initial: &Image<H>) -> Result {
        if !network_modal(initial.pixels().as_chunks::<3>().0) {
            return Ok(());
        }
        let mut f = initial.clone();
        let mut passes = 0;
        let mut connected = false;
        let deadline = self.now()
            + self
                .network
                .max_wait_seconds
                .unwrap_or(90.)
                .clamp(10., 600.);
        while self.now() < deadline {
            self.io.check()?;
            let action = self.io.classify(&f, passes);
            let (point, wait) = match action {
                Step::Reconnect(p) if network_modal(f.pixels().as_chunks::<3>().0) => {
                    self.release();
                    let now = self.now();
                    let window = self
                        .network
                        .window_seconds
                        .unwrap_or(600.)
                        .clamp(10., 3600.);
                    self.reconnects.retain(|t| now - t < window);
                    if self.network.enabled == Some(false)
                        || self.reconnects.len()
                            >= self.network.max_retries.unwrap_or(3).clamp(1, 20)
                    {
                        return Err("已禁用自动重连或短时间内重连次数达到上限。".into());
                    }
                    self.reconnects.push(now);
                    connected = true;
                    self.io.log("检测到断线提示，尝试重新连接。");
                    (Some(p), 3.)
                }
                _ if !connected => return Ok(()),
                Step::Ready if self.tab(&f) => return Err(Stop::Rescan),
                Step::Enter(p) | Step::Start(p) => (Some(p), 2.),
                Step::Dismiss(p) | Step::Pass(p) if passes < 6 => {
                    passes += 1;
                    (Some(p), 0.8)
                }
                Step::Wait | Step::Ready => (None, 0.75),
                _ => return Err("网络重连遇到无法安全处理的弹窗。".into()),
            };
            if let Some(p) = point {
                self.io.point(p, true)?
            }
            self.io.wait(wait)?;
            f = self.capture()?;
        }
        Err("网络重连超时，未回到游戏主界面。".into())
    }
    pub fn low_toast(&self, f: &Image<H>) -> bool {
        let Some(t) = &self.toast else { return false };
        let p = f.pixels().as_chunks::<3>().0;
        let mut dark = [0usize; 108];
        for (j, n) in dark.iter_mut().enumerate() {
            *n = p[(j + 136) * 1280 + 585..][..110]
                .iter()
                .filter(|&&[b, g, r]| b < 118 && g < 118 && r < 122 && r.abs_diff(b) < 35)
                .count();
        }
        if dark.iter().sum::<usize>() < 1901 {
            return false;
        }
        let mut crop = Vec::with_capacity(520 * 108 * 3);
        for row in 136..244 {
            crop.extend_from_slice(&f.pixels()[(row * 1280 + 380) * 3..][..1560]);
        }
        let gray = self.cv.gray(&crop, 520);
        let (w, h) = (t.width() as usize, t.height() as usize);
        let small = self.cv.resize(
            t,
            w,
            1,
            (w, (h as f64 * 0.9).round_ties_even() as usize),
            LINEAR,
        );
        for tpl in [t.as_raw().as_slice(), small.as_slice()] {
            let h = tpl.len() / w;
            if h > 108 || w > 520 || h < 6 {
                continue;
            }
            let (score, x, y) = self.cv.best(&gray, 520, tpl, w, 1);
            if score < 0.78 || dark[y..y + h].iter().sum::<usize>() * 100 < 45 * h * 110 {
                continue;
            }
            let mut patch = Vec::with_capacity(h * w);
            for j in y..y + h {
                patch.extend_from_slice(&gray[j * 520 + x..][..w]);
            }
            let mut margin = [&patch[..3 * w], &patch[(h - 3) * w..]].concat();
            if percentile(&mut margin, 0.5) <= 115.
                && percentile(&mut patch, 0.96) - percentile(&mut patch, 0.15) >= 65.
            {
                return true;
            }
        }
        false
    }
    pub fn status(&mut self, f: &Image<H>, confirming: bool, exhausted: bool) -> Result {
        let mut forced = exhausted;
        if self.now() >= self.next_status {
            self.next_status = self.now() + if confirming { 0.45 } else { 2. };
            let s = center(f.as_ref())?;
            if s.contains("联机生机值已耗尽")
                || (s.contains("vitality")
                    && (s.contains("multiplayer") || s.contains("co-op"))
                    && ["exhausted", "depleted", "out of"]
                        .iter()
                        .any(|k| s.contains(k)))
            {
                return Err("联机生机值已耗尽。".into());
            }
            forced |= low_text(&s);
        }
        forced |= self.low_toast(f);
        let p = f.pixels().as_chunks::<3>().0;
        let zero = self.food.key(p).is_some_and(|k| self.food.hungry(p, k));
        if !forced && (confirming || self.now() < self.grace || !zero) {
            return Ok(());
        }
        self.release();
        if !self.opts.auto_eat || (forced && self.recoveries >= 2) {
            return Err(LOW.into());
        }
        let mut img = f.clone();
        for attempt in 1..=2 {
            let deadline = self.now() + 5.2;
            let mut last = None;
            loop {
                self.io.check()?;
                if self.now() >= deadline {
                    return Err(LOW.into());
                }
                let p = img.pixels().as_chunks::<3>().0;
                let state = self
                    .food
                    .key(p)
                    .filter(|_| self.tab(&img) && self.io.clear(&img))
                    .map(|key| {
                        if zero && !self.food.hungry(p, key) && !self.low_toast(&img) {
                            0
                        } else if self.food.empty(p, key) {
                            1
                        } else {
                            2
                        }
                    });
                if state == last {
                    match state {
                        Some(0) => {
                            self.grace = self.now() + 5.;
                            return Err(Stop::Rescan);
                        }
                        Some(1) => return Err(LOW.into()),
                        Some(2) => break,
                        _ => {}
                    }
                }
                last = state;
                self.io.wait(if state.is_some() { 0.35 } else { 0.20 })?;
                img = self.capture()?;
            }
            self.tap(Key::Food, 0.)?;
            self.io
                .log(&format!("已发送第 {attempt} 次进食按键，等待体力恢复。"));
            let start = self.now();
            let mut animation = false;
            while self.now() - start < 4.2 {
                self.io
                    .wait((4.2 - (self.now() - start)).clamp(0.001, 0.45))?;
                img = self.capture()?;
                let p = img.pixels().as_chunks::<3>().0;
                let key = self.food.key(p);
                if key.is_none() && !self.tab(&img) {
                    animation = true;
                    continue;
                }
                if !key.is_some_and(|k| self.food.hungry(p, k))
                    && (key.is_some() || animation)
                    && !self.low_toast(&img)
                    && !low_text(&center(img.as_ref())?)
                    && (!forced || animation || self.now() - start >= 0.9)
                {
                    self.recoveries = if forced { self.recoveries + 1 } else { 0 };
                    self.grace = self.now() + 5.;
                    self.io.log("已自动按 Z 补充食物。");
                    return Err(Stop::Rescan);
                }
            }
        }
        Err(LOW.into())
    }
}
