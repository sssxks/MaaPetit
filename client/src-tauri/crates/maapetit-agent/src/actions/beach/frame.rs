use super::super::{assist::DialogueState as State, claim::Screen, harvest};
use super::{
    desktop::{Host, Key, Result, Stop},
    reward::{self, Reward},
    runtime::{Image, Run},
};
use std::rc::Rc;

fn page(s: State) -> bool {
    matches!(s, State::Typing | State::Advance)
}
fn changed(a: &[u8], b: &[u8], [x, y, w, h]: [i32; 4]) -> bool {
    let mut n = 0;
    for row in y..y + h {
        let i = (row * 1280 + x) as usize * 3;
        for (p, q) in a[i..][..3 * w as usize]
            .chunks_exact(3)
            .zip(b[i..].chunks_exact(3))
        {
            if p.iter().zip(q).any(|(&u, &v)| u.abs_diff(v) >= 18) {
                n += 1;
                if n * 2500 >= w * h {
                    return true;
                }
            }
        }
    }
    false
}
impl<H: Host> Run<H> {
    pub fn capture(&mut self) -> Result<Image<H>> {
        let f = self.io.capture(&self.cv)?;
        self.observe(&f, false);
        Ok(f)
    }
    pub fn frame(&mut self, following: bool) -> Result<Image<H>> {
        self.io.check()?;
        let f = self.io.capture(&self.cv)?;
        self.count.frames += 1;
        self.observe(&f, true);
        self.io.check()?;
        self.reconnect(&f)?;
        self.io.check()?;
        if !self.results.pending.is_empty() || self.results.showcase.is_some() {
            self.rewards(&f, following)?;
        }
        if self.opts.record && self.now() >= self.next_record {
            let probe = !self.account_checked && self.results.catches == 0;
            self.io
                .journal(Some(&f), (!probe).then(|| self.metadata()).as_ref(), None)?;
            self.next_record = self.now() + if probe { 2. } else { 20. };
            self.account_checked = true;
        }
        Ok(f)
    }
    pub fn expire(&mut self, now: f64) {
        while let Some(p) = self.results.expire(now) {
            self.checkpoint("running", "");
            self.io.log(&format!(
                "赶海第 {} 次出钳未确认收获（已过 {:.2} 秒）。",
                p.number,
                now - p.issued
            ));
        }
        if self.results.pending.is_empty() {
            self.baseline = None;
        }
    }
    fn credit(&mut self, f: &Image<H>, r: Reward, dialogue: bool) -> Result<bool> {
        let now = self.now();
        let Some(p) = self.results.credit(r, now, dialogue) else {
            return Ok(false);
        };
        self.baseline = None;
        self.checkpoint("running", "");
        if self.opts.record {
            self.io
                .journal(Some(f), Some(&self.metadata()), Some((r, false)))?;
        }
        self.io.log(&format!(
            "第 {} 次出钳，赶海收获「{}」({}/{})。{}延迟 {:.2} 秒。",
            p.number,
            r.name,
            self.results.catches,
            self.opts.limit,
            if dialogue {
                "捕获展示"
            } else {
                "收获提示"
            },
            now - p.issued
        ));
        self.post_sweep = true;
        self.cooldown = 0.;
        Ok(Some(p.pursuit) == self.pursuit && self.target.is_none_or(|t| Some(t.id) == p.kind))
    }
    pub fn bubble(&mut self, f: &Image<H>) -> State {
        self.dialogue.observe(f.pixels().as_chunks::<3>().0)
    }
    fn settle(
        &mut self,
        mut f: Image<H>,
        mut s: State,
        roi: [i32; 4],
    ) -> Result<(Image<H>, State)> {
        let mut stable = 0;
        for _ in 0..12 {
            if s != State::Typing {
                break;
            }
            self.io.wait(0.18)?;
            let fresh = self.capture()?;
            s = self.bubble(&fresh);
            if !page(s) {
                break;
            }
            if changed(f.pixels(), fresh.pixels(), roi) {
                stable = 0
            } else {
                stable += 1
            }
            f = fresh;
            if stable >= 3 {
                break;
            }
        }
        Ok((f, s))
    }
    pub fn dialogue_result(&mut self, f: &Image<H>, state: State) -> Result {
        if !page(state) {
            return Ok(());
        }
        self.stop()?;
        let appeared = self.now();
        let scale = self.io.scale();
        let y = 720 - (180. * scale).round_ties_even() as i32 - 4;
        let roi = [
            370,
            y,
            530,
            724 - y - (52. * scale).round_ties_even() as i32,
        ];
        let (frame, mut s) = self.settle(f.clone(), state, roi)?;
        self.io.check()?;
        let Some(mut r) = reward::showcase(&frame.read(roi)?, roi) else {
            return Ok(());
        };
        let same = self
            .results
            .showcase
            .filter(|(prev, _)| prev.name == r.name);
        if self.results.pending.is_empty()
            && same.is_none()
            && (self.results.showcase.is_some() || !r.new)
        {
            return Ok(());
        }
        if page(s) {
            let mut next = frame.clone();
            for _ in 0..8 {
                let (settled, _) = self.settle(next, s, roi)?;
                let lines = settled.read(roi)?;
                r.radiant |= lines.iter().any(|h| {
                    h.score >= 0.65
                        && (h.text.contains("焕彩")
                            || h.text.contains("煥彩")
                            || h.text.to_ascii_lowercase().contains("radiant"))
                });
                self.tap(Key::Skip, 0.)?;
                self.io.wait(0.45)?;
                next = self.capture()?;
                s = self.bubble(&next);
                if !page(s) && !self.tab(&next) {
                    self.io.wait(0.35)?;
                    next = self.capture()?;
                    s = self.bubble(&next);
                }
                if !page(s) {
                    break;
                }
            }
            self.io.check()?;
        }
        if let Some((prev, _)) = same {
            r.radiant &= !prev.radiant;
            if self.opts.record {
                self.io
                    .journal(Some(&frame), Some(&self.metadata()), Some((r, true)))?;
            }
            self.results.showcase = None;
        } else {
            if let Some(n) = self.results.restore(appeared, r.new) {
                self.io
                    .log(&format!("首次捕获展示晚到，补记第 {n} 次出钳。"));
            }
            self.credit(&frame, r, true)?;
        }
        Err(Stop::Rescan)
    }
    fn rewards(&mut self, f: &Image<H>, following: bool) -> Result {
        let now = self.now();
        self.expire(now);
        if self.results.showcase.is_some_and(|(_, until)| now > until) {
            self.results.showcase = None;
        }
        if self.results.pending.is_empty() && self.results.showcase.is_none() {
            return Ok(());
        }
        let s = self.bubble(f);
        if s != State::None {
            return self.dialogue_result(f, s);
        }
        if self.results.pending.is_empty() {
            return Ok(());
        }
        let visible = harvest::has_toast(f.pixels());
        if !visible && (following || now < self.results.next_ocr) {
            return Ok(());
        }
        if !following && now >= self.next_status {
            self.status(f, true, false)?;
        }
        self.results.next_ocr = now + 0.20;
        let read =
            |f: &Rc<H::Image>| -> Result<_> { Ok(reward::stack(&f.read([64, 326, 450, 128])?)) };
        if let Some(before) = self.baseline.take() {
            self.results
                .baseline(read(&before)?, harvest::has_toast(before.pixels()));
        }
        let names = read(f)?;
        self.io.check()?;
        let mut caught = false;
        for r in self.results.fresh(names, visible) {
            if self.done() || self.results.pending.is_empty() {
                break;
            }
            caught |= self.credit(f, r, false)?;
        }
        if caught || self.done() {
            return Err(if self.pursuit.is_some() {
                Stop::Caught
            } else {
                Stop::Rescan
            });
        }
        Ok(())
    }
}
