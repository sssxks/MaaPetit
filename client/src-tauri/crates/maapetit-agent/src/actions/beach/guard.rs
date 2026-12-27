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
        self.toast_matches(f, self.toast.as_ref())
    }
    fn toast_matches(&self, f: &Image<H>, tpl: Option<&image::GrayImage>) -> bool {
        let Some(t) = tpl else { return false };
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
        self.recover_food(f.clone(), zero, forced)?;
        self.grace = self.now() + 5.;
        self.recoveries = if forced { self.recoveries + 1 } else { 0 };
        Err(Stop::Rescan)
    }
    fn tool_idle(&self, f: &Image<H>) -> bool {
        self.tackle
            .as_ref()
            .map_or_else(|| self.tab(f), |t| t.resting(f.pixels()))
    }
    fn ready_to_eat(&mut self, f: &Image<H>) -> bool {
        self.tool_idle(f)
            && !self.tackle.as_ref().is_some_and(|t| t.shifted(f.pixels()))
            && !overlay::map(&self.cv, f.pixels())
            && !assist::incoming_call(f.pixels().as_chunks::<3>().0)
            && overlay::cue(f.pixels()).is_none()
            && self.bubble(f) == DialogueState::None
    }
    fn slot(&self, f: &Image<H>) -> Option<(bool, bool)> {
        let p = f.pixels().as_chunks::<3>().0;
        let key = self.food.key(p)?;
        Some((self.food.hungry(p, key), !self.food.empty(p, key)))
    }
    fn restored(&self, f: &Image<H>, forced: bool) -> Result<bool> {
        Ok(self.tool_idle(f)
            && !self.slot(f).is_some_and(|s| s.0)
            && (!forced || !self.low_toast(f) && !low_text(&center(f.as_ref())?)))
    }
    fn close_bag(&mut self, f: &mut Image<H>, guard: &mut super::meal::BagGuard) -> Result {
        self.tap(Key::Menu, 0.)?;
        let mut empty = false;
        for _ in 0..20 {
            self.io.wait(0.18)?;
            *f = self.capture()?;
            let slot = self.slot(f);
            let visible = slot.is_none()
                && self
                    .bag
                    .as_ref()
                    .is_some_and(|b| b.visible(&self.cv, f.pixels()));
            if guard.close(visible, self.now()) {
                self.tap(Key::Menu, 0.)?
            }
            if let Some((_, configured)) = slot.filter(|_| self.ready_to_eat(f)) {
                if configured {
                    return Ok(());
                }
                if empty {
                    break;
                }
                empty = true
            } else {
                empty = false
            }
        }
        Err(LOW.into())
    }
    fn settle_food(&mut self, f: &mut Image<H>, miracle: bool, forced: bool) -> Result<bool> {
        *f = self.capture()?;
        for pass in 0..=2 {
            let deadline = self.now() + if miracle { 4.2 } else { 1.2 };
            loop {
                if self.restored(f, forced)? {
                    return Ok(true);
                }
                if self.slot(f).is_some_and(|s| s.0) {
                    return Ok(false);
                }
                let rem = deadline - self.now();
                if rem <= 0. {
                    break;
                }
                self.io.wait(rem.min(0.4))?;
                *f = self.capture()?;
            }
            if pass == 2 || self.food_dialog(f, pass + 1)?.is_none() {
                break;
            }
            *f = self.capture()?;
        }
        Err(LOW.into())
    }
    fn recover_food(&mut self, mut f: Image<H>, zero: bool, forced: bool) -> Result {
        #[derive(PartialEq, Clone, Copy)]
        enum State {
            Ready,
            Empty,
            Recovered,
        }
        let (mut animation, mut spent, mut retries) = (false, 0., 0);
        if !self.tool_idle(&f) && self.slot(&f).is_none() {
            if let Some(miracle) = self.food_dialog(&f, 0)? {
                if self.settle_food(&mut f, miracle, forced)? {
                    return Ok(());
                }
            }
        }
        'attempt: for attempt in 1..=2 {
            let started = self.now();
            let deadline = started + 13.2 - spent;
            let mut end = deadline.min(started + 5.2);
            let mut previous = None;
            loop {
                self.io.check()?;
                if self.now() >= end {
                    if retries >= 2 || self.now() >= deadline {
                        return Err(LOW.into());
                    }
                    if retries == 0
                        && overlay::cue(f.pixels()).is_some()
                        && !overlay::map(&self.cv, f.pixels())
                        && self.bubble(&f) == DialogueState::None
                        && !assist::incoming_call(f.pixels().as_chunks::<3>().0)
                    {
                        let fresh = self.capture()?;
                        if overlay::cue(fresh.pixels()).is_some() {
                            if let Step::Dismiss(p) | Step::Pass(p) = self.io.classify(&fresh, 0) {
                                self.io.point(p, true)?;
                                self.io.wait(0.8)?
                            }
                        }
                    } else if retries == 1 {
                        self.release()
                    }
                    end = deadline.min(self.now() + [3., 5.][retries]);
                    retries += 1;
                    previous = None;
                    f = self.capture()?;
                    continue;
                }
                let mut state = None;
                let slot = self.slot(&f);
                if !self.toast_matches(&f, self.rejected.as_ref()) && self.ready_to_eat(&f) {
                    if (animation || zero && slot.is_some())
                        && !self.low_toast(&f)
                        && self.restored(&f, forced)?
                    {
                        state = Some(State::Recovered)
                    } else if let Some((_, configured)) = slot {
                        state = Some(if configured {
                            State::Ready
                        } else {
                            State::Empty
                        })
                    }
                } else if slot.is_none() && !self.tool_idle(&f) {
                    if let Some(miracle) = self.food_dialog(&f, 0)? {
                        if self.settle_food(&mut f, miracle, forced)? {
                            return Ok(());
                        }
                    }
                }
                if self.now() >= end {
                    continue;
                }
                if state == previous {
                    match state {
                        Some(State::Recovered) => return Ok(()),
                        Some(State::Empty) => return Err(LOW.into()),
                        Some(State::Ready) => break,
                        None => {}
                    }
                }
                previous = state;
                self.io
                    .wait((end - self.now()).max(0.).min(if state.is_some() {
                        0.35
                    } else {
                        0.2
                    }))?;
                f = self.capture()?;
            }
            spent += self.now() - started;
            let mut bag = super::meal::BagGuard::default();
            animation = false;
            let press = self.now();
            if !self.io.tap(Key::Food, 0.)? {
                self.io.check()?;
                f = self.capture()?;
                continue;
            }
            self.io
                .log(&format!("已发送第 {attempt} 次进食按键，等待体力恢复。"));
            let mut deadline = press + 4.2;
            let mut confirms = 0;
            loop {
                let remaining = deadline - self.now();
                if remaining > 0. {
                    self.io
                        .wait(remaining.min(if bag.hits > 0 { 0.18 } else { 0.45 }))?
                }
                f = self.capture()?;
                let slot = self.slot(&f);
                let idle = self.tool_idle(&f);
                let in_bag = slot.is_none()
                    && self
                        .bag
                        .as_ref()
                        .is_some_and(|b| b.visible(&self.cv, f.pixels()));
                if bag.close(in_bag, self.now()) {
                    animation = false;
                    self.close_bag(&mut f, &mut bag)?;
                    continue 'attempt;
                }
                if in_bag {
                    animation = false;
                    if self.now() >= deadline {
                        return Err(LOW.into());
                    }
                    continue;
                }
                if self.toast_matches(&f, self.rejected.as_ref()) {
                    animation = false;
                    break;
                }
                animation |= !idle;
                let evidence = animation || zero && slot.is_some_and(|s| !s.0);
                if (slot.is_some() || evidence)
                    && self.restored(&f, forced)?
                    && (!forced || evidence || self.now() - press >= 0.9 || self.now() >= deadline)
                {
                    self.io.log("已自动按 Z 补充食物。");
                    return Ok(());
                }
                if !idle && slot.is_none() {
                    match self.food_dialog(&f, confirms)? {
                        Some(true) => {
                            confirms += 1;
                            deadline = deadline.max(self.now() + 4.2);
                            continue;
                        }
                        Some(false) => {
                            if self.settle_food(&mut f, false, forced)? {
                                return Ok(());
                            }
                            continue 'attempt;
                        }
                        None => {}
                    }
                }
                if self.now() >= deadline {
                    break;
                }
            }
            if let Some(miracle) = self.food_dialog(&f, 0)? {
                if self.settle_food(&mut f, miracle, forced)? {
                    return Ok(());
                }
            }
        }
        Err(LOW.into())
    }
}
