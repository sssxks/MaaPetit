use super::{
    clamp::describe,
    desktop::{Host, Result, Stop},
    motion::Walk,
    pursuit::Pursuit,
    runtime::{Image, Run},
    species::{Decision, Observation, Plan},
    terrain::Skip,
    Detection,
};

impl<H: Host> Run<H> {
    fn nudge(&mut self, p: &mut Pursuit<H>, f: &Image<H>, prompt: bool) -> Result {
        if prompt || !self.held || self.walk != Walk::STOP || p.sweep != 0 {
            p.still = None;
            return Ok(());
        }
        let now = self.now();
        if now - *p.still.get_or_insert(now) < 3. {
            return Ok(());
        }
        let (x, y) = p.state.target.center();
        if p.state.misses > 0 || y >= self.feet() - 18. || (p.stepped && p.state.lock.streak < 3) {
            return Ok(());
        }
        p.still = Some(now);
        if (x - 640.).abs() > 110. {
            return self.adjust(p, if x < 640. { -48 } else { 48 }, 0);
        }
        if !self.lane(f, Walk::FORWARD, false)? {
            return Ok(());
        }
        self.io.check()?;
        self.pulse(Walk::FORWARD, 0.10)?;
        p.still = Some(self.now());
        p.remember(Walk::FORWARD);
        p.cue = 2;
        Ok(())
    }
    fn apply(
        &mut self,
        p: &mut Pursuit<H>,
        f: &Image<H>,
        plan: &Plan,
        prompt: bool,
    ) -> Result<Option<bool>> {
        use Decision::*;
        let d = p.state.target;
        let cautious = d.id >= 5;
        let step = matches!(d.species(), 5 | 7);
        let a = plan.action;
        if p.state.pending.is_some() {
            self.stop()?;
            return Ok(None);
        }
        if p.cue > 0 && step {
            p.cue -= 1;
            if prompt && self.held {
                return Ok(Some(true));
            }
        }
        if cautious
            && p.state.misses == 0
            && matches!(a, Approach | Wait)
            && (p.state.step == 1 || p.pose.is_some() || a == Wait)
        {
            let dy = self.lift(d, None);
            if dy != 0 {
                self.adjust(p, 0, dy)?;
            }
        }
        if p.state.lock.waiting || a == Wait || (p.state.lock.front && a != Release) {
            self.sneak(f)?;
            if p.pose.is_none() {
                p.pose = Some(self.now());
                if a == Wait {
                    self.trace(match (d.pose(), d.species()) {
                        (Some(9), _) => "螯龙虾举钳，停步等待。",
                        (_, 7) => "螯龙虾位置识别到海螯虾正面，保持锁定并停步等待。",
                        _ => "海螯虾正面朝向角色，停步等待。",
                    })
                }
            }
            if p.state.misses == 0 && p.sweep != 0 {
                self.adjust(p, -p.sweep, 0)?;
                p.sweep = 0;
                p.still = None;
                return Ok(None);
            }
        } else if a == Hold {
            p.pose = None;
            self.sneak(f)?;
        } else if a == Release && d.id == 10 {
            return Ok(Some(true));
        } else if p.state.lock.exhausted() && a != Release {
            self.stop()?;
        } else if cautious && (p.sweep != 0 || p.stepped) && (p.state.misses == 0 || a == Release) {
            self.stop()?;
            let (dx, keys) = p.course.realign(p.sweep, 8.);
            if self.lane(f, keys, false)? {
                if dx != 0 {
                    self.camera(dx, 0)?;
                }
                self.pulse(keys, 0.06)?;
                p.remember(keys);
                p.blocked = false;
                p.record(dx, 0, self.io.scale(), true);
                p.state.angle = 0.;
            } else {
                self.stop()?;
                self.io.wait(0.045)?;
            }
            p.state.prompts = 0;
            p.state.lock.prompts = 0;
        } else if matches!(a, Release | Tap) {
            return Ok(Some(a == Release));
        } else {
            let waited = p.pose.take().is_some();
            p.close |= p.state.misses == 0
                && (d.center().0 - 640.).abs() <= 240.
                && d.rect[3] >= 360. + 90. * self.io.scale();
            if cautious && (p.state.step == 1 || waited) {
                self.stop()?;
            } else if plan.running && p.state.misses > 0 {
                let mut keys = Walk::bearing(p.course.relative(p.sweep, 8.));
                if !p.turning && keys.forward <= 0 {
                    keys = Walk {
                        forward: 1,
                        side: if keys.side < 0 { -1 } else { 1 },
                    };
                }
                if !self.lane(f, keys, p.state.misses >= 2)? {
                    self.stop()?;
                    self.trace("虾蟹搜索方向受阻，恢复沿岸巡逻。");
                    return Err(Stop::Lost);
                }
                self.walk(keys)?;
                self.sprint(f, "walk_chase")?;
            } else if p.state.misses >= if cautious { 1 } else { 2 } {
                self.stop()?;
            } else if p.state.misses == 0 && !self.advance(f, p, plan, waited)? {
                return Err(Stop::Lost);
            }
        }
        if step {
            self.nudge(p, f, prompt)?;
        }
        Ok(None)
    }
    fn next_chase(&mut self, p: &mut Pursuit<H>, searching: bool) -> Result<Image<H>> {
        let lock = &mut p.state.lock;
        let delay = if lock.lowered > 0 {
            0.032
        } else if lock.confirmed && p.state.misses >= 12 {
            0.065
        } else if searching {
            if p.worker {
                0.016
            } else {
                0.032
            }
        } else if p.moved {
            0.008
        } else if !p.worker {
            0.004
        } else {
            0.
        };
        if delay > 0. {
            self.io.wait(delay)?;
        }
        p.moved = false;
        let mut f = self.frame(false)?;
        if self.opts.contour && self.walk.forward > 0 && self.snow(&f, self.feet()) {
            self.stop()?;
        }
        while self.blocked(&f)? {
            self.stop()?;
            lock.lowered = 0;
            if !lock.confirmed {
                return Err(Stop::Lost);
            }
            lock.prompts = 0;
            self.io.wait(0.12)?;
            f = self.frame(false)?;
        }
        Ok(f)
    }
    fn blocked_return(&mut self, p: &Pursuit<H>) -> Result<Option<Image<H>>> {
        self.stop()?;
        let until = p.until.min(self.now() + 0.35);
        while self.now() < until {
            self.io.wait(0.024)?;
            let fresh = self.frame(false)?;
            if self.now() >= until || self.blocked(&fresh)? {
                break;
            }
            if self.prompt(&fresh, false) {
                return self.clamp(fresh, false);
            }
        }
        Ok(None)
    }
    fn approach(
        &mut self,
        t: Detection,
        mut f: Image<H>,
        prompt: Option<bool>,
        due: bool,
    ) -> Result<Option<Image<H>>> {
        self.running_exit = false;
        let mut last = self.now();
        let mut prompt = if t.id >= 5 {
            self.sneak(&f)?;
            self.prompt(&f, false)
        } else {
            prompt.unwrap_or_else(|| self.prompt(&f, true))
        };
        if matches!(t.id, 3 | 4) && prompt {
            self.stop()?;
            self.sprint(&f, "sneak")?;
        }
        let mut p = Pursuit::<H>::new(t);
        p.due = due;
        if matches!(t.id, 1 | 2) {
            p.reference = Some(f.clone());
        }
        p.worker = t.id < 5 && !self.held;
        if p.worker && t.overlaps(self.io.scale()) {
            p.until = self.now() + 1.5;
        }
        self.target = Some(t);
        self.count.acquired += 1;
        self.io.log(&format!(
            "赶海追捕 #{}，{}。",
            self.count.acquired,
            describe(Some(t))
        ));
        loop {
            self.io.check()?;
            let plan = p.state.plan(Observation {
                now: self.now(),
                prompt,
                held: self.held,
                walk: self.walk,
                feet: self.feet(),
                scale: self.io.scale(),
                pitch: self.pitch,
                confidence: self.opts.confidence,
            });
            if plan.locked {
                self.trace("已多帧确认螯龙虾，保持按住左键，遮挡时分段横移，等黄色赶海钳提示。")
            }
            match self.apply(&mut p, &f, &plan, prompt) {
                Ok(Some(release)) => return self.clamp(f, release),
                Ok(None) => {}
                Err(Stop::Lost) if p.turning && p.until > self.now() => {
                    return self.blocked_return(&p)
                }
                Err(e) => return Err(e),
            }
            let max = if self.held || p.state.target.id >= 5 {
                28
            } else {
                12
            };
            if !p.state.lock.confirmed && p.state.misses >= max {
                self.running_exit = plan.running && self.walk.forward > 0;
                self.io
                    .log(&format!("连续 {} 帧未匹配目标，恢复巡逻。", p.state.misses));
                return Ok(None);
            }
            if p.state.lock.confirmed && p.state.misses == max {
                self.trace("螯龙虾暂时被遮挡，继续按住左键搜索。");
            }
            let searching = (4..12).contains(&p.state.misses);
            f = self.next_chase(&mut p, searching)?;
            let now = self.now();
            prompt = match self.update(&f, &mut p, &plan, now - last, searching) {
                Err(Stop::Prompt) => return self.clamp(self.last.clone().unwrap(), false),
                other => other?,
            };
            last = now;
            if p.empty >= p.limit() {
                self.io.log(&format!(
                    "连续 {} 帧未找到螯龙虾和黄色提示，结束搜索，恢复巡逻。",
                    p.empty
                ));
                return Ok(None);
            }
            if p.state.conflicts >= 3 && p.pose.is_some_and(|at| self.now() - at >= 6.) {
                self.stop()?;
                self.retry_at = self.now() + 5.;
                self.prompt_used = true;
                self.target = Some(p.state.target);
                self.terrain.skip = Some(Skip {
                    target: p.state.target,
                    conflict: true,
                    until: self.retry_at,
                    yaw: self.yaw,
                    pitch: self.pitch,
                });
                self.trace("举钳与虾蟹识别结果反复冲突，暂时跳过该目标，恢复巡逻。");
                return Ok(None);
            }
        }
    }
    pub fn pursue(
        &mut self,
        mut t: Detection,
        mut f: Image<H>,
        mut prompt: Option<bool>,
        resume: bool,
        due: bool,
        overhead: bool,
    ) -> Result {
        let (caught, issued) = (self.results.catches, self.results.attempts);
        self.overhead = overhead;
        self.pitch = if overhead { 540 } else { 0 };
        self.pursuit = Some(issued + 1);
        let result = (|| -> Result {
            for attempt in 0..=2 {
                self.target = Some(t);
                let before = match self.approach(t, f.clone(), prompt, due && attempt == 0) {
                    Err(Stop::Lost) => None,
                    v => v?,
                };
                if !(resume && self.running_exit) {
                    self.stop()?;
                }
                let Some(before) = before else {
                    self.io.log(&format!(
                        "追捕 #{} 未出钳，最后识别 {}。",
                        self.count.acquired,
                        describe(self.target)
                    ));
                    if self
                        .terrain
                        .skip
                        .as_ref()
                        .is_some_and(|s| Some(s.target) == self.target)
                    {
                        self.target = None;
                    } else if self.held || self.target.is_some_and(|d| d.pose().is_some()) {
                        self.prompt_used = true;
                        self.retry_at = f64::INFINITY;
                    }
                    self.loss(&f);
                    break;
                };
                let Some((next, fresh)) = self.confirm(before, attempt < 2)? else {
                    break;
                };
                t = next;
                f = fresh;
                prompt = None;
            }
            Ok(())
        })();
        self.pursuit = None;
        let carry = result.is_ok()
            && resume
            && self.running_exit
            && !self.sand.returning
            && self.walk.forward > 0
            && !self.held
            && self.io.check().is_ok();
        if !carry {
            self.release();
        }
        let mut dy = if overhead { 0 } else { self.pitch };
        self.overhead = false;
        self.pitch = 0;
        if !matches!(result, Err(Stop::Stopped | Stop::Rescan)) && self.io.check().is_ok() {
            while dy > 0 {
                let lift = dy.min(240);
                self.camera(0, -lift)?;
                dy -= lift;
                self.io.wait(0.06)?;
            }
            self.io.check()?;
        }
        if result != Err(Stop::Caught) {
            result?
        }
        if self.results.catches > caught {
            self.cooldown = 0.;
            self.prompt_used = false;
            self.retry_at = 0.;
        } else {
            let fired = self.results.attempts > issued;
            self.cooldown = if fired || self.running_exit {
                0.
            } else {
                self.now() + 0.35
            };
            self.sibling = 0.;
            if fired && self.retry_at.is_infinite() {
                self.retry_at = self.now() + 0.6;
            }
        }
        self.heading.arm();
        if !self.opts.contour {
            self.sand.finish();
        }
        Ok(())
    }
}
