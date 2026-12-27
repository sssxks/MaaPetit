use super::{
    desktop::{Host, Result, Stop},
    motion::{Motion, Walk},
    pursuit::Pursuit,
    runtime::{Image, Run},
    species::Plan,
    tracking::{dist, priority, project},
    Detection,
};

fn sweep(n: u32, swept: f64) -> f64 {
    match n {
        4 => 10.,
        5..=9 => (-22. - swept) / (10 - n) as f64,
        10..=11 => -swept / (12 - n) as f64,
        _ => 0.,
    }
}
impl<H: Host> Run<H> {
    fn eligible(&self, d: Detection) -> bool {
        d.id <= 10
            && d.score >= self.opts.confidence
            && (d.id >= 5 || !self.terrain.inland(d.center()))
    }
    fn missing(
        &mut self,
        f: &Image<H>,
        p: &mut Pursuit<H>,
        plan: &Plan,
        hits: &[Detection],
        prompt: bool,
        searching: bool,
        near: bool,
        level: f64,
    ) -> Result {
        let d = p.state.target;
        let (x, y) = d.center();
        let velocity = p.state.motion.vel.0;
        p.state.lock.streak = 0;
        p.state.misses += 1;
        self.count.missed += 1;
        let n = p.state.misses;
        if n == 1 {
            p.swept = 0.;
            p.base_yaw = p.yaw;
            p.base_pitch = self.pitch - p.pitch;
            p.dir = if p.turning {
                1_f64.copysign(p.state.angle)
            } else if velocity.abs() > 35. {
                velocity.signum()
            } else if p.state.escape != 0. {
                p.state.escape
            } else if x >= 640. {
                1.
            } else {
                -1.
            };
        }
        p.expected = (0., 0.);
        let off = (x - 640.).abs();
        let close = p.close || plan.steer.arrival || y >= 310.;
        let fleeing = off >= 220. || velocity.abs() >= 65.;
        let lookback = !self.held
            && d.pose().is_none()
            && ((fleeing && ((matches!(n, 1 | 3) && off >= 220.) || n == 2))
                || (close && matches!(n, 2 | 3)));
        let turn = if p.state.lock.swept || p.state.lock.exhausted() {
            0.
        } else {
            sweep(n, p.swept)
        };
        if n == 4 {
            self.trace(if plan.running {
                "连续 4 帧未匹配目标，继续步行换角度搜索。"
            } else {
                "连续 4 帧未匹配目标，停步换角度搜索。"
            })
        }
        let after = p.state.lock.confirmed && n >= 12;
        if d.id >= 5 && (n <= 3 || after) {
            if prompt && p.state.occluded {
                return Ok(());
            }
            let radius = if after { 240. } else { 200. };
            let dy = self.lift(d, Some(radius));
            if dy != 0 {
                self.adjust(p, 0, dy)?;
            } else if p.state.lock.confirmed
                && n >= 2
                && !prompt
                && ((after && off <= radius)
                    || (self.pitch >= 531 && (near || (off <= 175. && level >= 300.))))
                && (!p.state.lock.front || after)
                && !hits.iter().any(|v| v.pose().is_some())
                && self.peek(f, &mut p.state.lock, x)?
            {
                p.stepped = true;
                p.still = None;
            }
        } else if plan.running && p.turning && n <= 3 {
            let mut turn = (p.course.relative(p.sweep, 8.) + 180.).rem_euclid(360.) - 180.;
            if turn == -180. && p.state.angle == 0. {
                turn = 180_f64.copysign(x - 640.);
            }
            if turn.abs() > 10. {
                let dx = (turn.clamp(-36., 36.) * 8.).round_ties_even() as i32;
                self.adjust(p, dx, 0)?;
                p.sweep += dx;
                p.base_yaw += dx as f64 / 8.;
            }
        } else if close && !fleeing && n == 1 && !self.held {
            let rem = 420 - self.pitch;
            if rem >= 40 {
                self.adjust(p, 0, rem.min(100))?;
            }
        } else if lookback || turn != 0. {
            if !plan.running {
                self.stop()?;
            }
            let dx = (p.dir * if turn == 0. { 10. } else { turn } * 8.).round_ties_even() as i32;
            p.swept += p.dir * dx as f64 / 8.;
            let dy = if n <= 2 && y >= 310. {
                (540 - self.pitch).clamp(0, 140)
            } else {
                0
            };
            self.adjust(p, dx, dy)?;
            p.sweep += dx;
        }
        if n >= 3 && turn == 0. && !searching && !self.held {
            // The legacy small-seafood strategy and spiny lobster both use strategy tier 2.
            let tier = |v: Detection| v.tier().min(2);
            if let Some(alt) = priority(hits.iter().copied().filter(|v| {
                self.eligible(*v)
                    && tier(*v) == tier(d)
                    && (!close || n >= 6 || dist(v.center(), d.center()) <= 260.)
            })) {
                p.state.target = alt;
                p.state.misses = 0;
                p.remember(Walk::FORWARD);
                self.target = Some(alt);
                p.close = false;
                p.state.motion = Motion::new(alt.center());
                p.expected = (0., 0.);
            }
        }
        Ok(())
    }
    pub fn update(
        &mut self,
        f: &Image<H>,
        p: &mut Pursuit<H>,
        plan: &Plan,
        dt: f64,
        searching: bool,
    ) -> Result<bool> {
        let d = p.state.target;
        let (x, y) = d.center();
        let watching = d.id < 5 && p.worker && self.now() < p.until;
        if watching && self.prompt(f, false) {
            return Err(Stop::Prompt);
        }
        let (matched, hits, full) = self.associate(f, p, plan, dt, searching, watching)?;
        if let Some(recovered) = p.state.review(matched, &hits, self.opts.confidence) {
            self.stop()?;
            self.trace("同一位置连续 3 帧确认海螯虾，恢复潜行追捕。");
            self.target = Some(recovered);
            *p = Pursuit::new(recovered);
            return Ok(false);
        }
        if (matched.is_none() && d.id >= 5) || matched.is_some_and(|v| v.pose().is_some()) {
            self.stop()?;
        }
        let better = p.state.preempt(matched, &hits, self.opts.confidence);
        if p.state.pending.is_some() {
            self.stop()?;
            return Ok(false);
        }
        if better.is_some() {
            self.sneak(f)?
        }
        let cautious = d.id >= 5 || better.is_some();
        let prompt = (!watching || cautious) && self.prompt(f, !cautious);
        if prompt && (cautious || (p.state.misses > 0 && !plan.running)) {
            self.stop()?;
        }
        let pitch = if p.state.misses > 0 {
            p.base_pitch
        } else {
            self.pitch - p.pitch
        };
        let scale = self.io.scale();
        let level = y - project(0., pitch, scale).1;
        let near = d.overlaps(scale)
            || plan.steer.radial <= 155.
            || ((x - 640.).abs() <= 105. && level >= 360. - 20. * scale);
        p.state.occluded = d.id >= 5
            && matched.is_none()
            && hits.is_empty()
            && near
            && d.pose().is_none()
            && !p.state.lock.waiting;
        p.state.lock.prompts =
            if p.state.lock.confirmed && p.state.misses >= 12 && p.state.occluded && prompt {
                p.state.lock.prompts + 1
            } else {
                0
            };
        if full {
            if let Some(sib) = priority(hits.iter().copied().filter(|v| {
                Some(*v) != matched && dist(v.center(), d.center()) > 55. && self.eligible(*v)
            })) {
                self.sibling = if sib.center().0 >= 640. { 1. } else { -1. };
            }
            if let Some(new) = better {
                self.trace(&format!(
                    "发现更高优先级目标 {}，切换追捕（原目标 {}）。",
                    new.id, d.id
                ));
                self.target = Some(new);
                *p = Pursuit::new(new);
                return Ok(prompt);
            }
        }
        if matched.is_some() || prompt {
            p.empty = 0;
        } else if p.state.lock.confirmed && full {
            p.empty += 1;
        }
        let Some(next) = matched else {
            if prompt && (d.id == 10 || p.cue > 0) && self.held {
                return Ok(true);
            }
            self.missing(f, p, plan, &hits, prompt, searching, near, level)?;
            return Ok(prompt);
        };
        if p.worker && full {
            p.until = if (next.center().0 - 640.).abs() <= 240. && next.id == d.id {
                self.now() + 1.5
            } else {
                0.
            };
        }
        if p.state.misses >= 4 {
            if d.species() == 7 {
                p.state.lock.swept = true;
            }
            p.state.motion = Motion::new(next.center());
            p.state.angle = 0.;
            p.state.escape = 0.;
            self.trace(&format!(
                "换角度搜索后已重新匹配目标，连续丢失 {} 帧。",
                p.state.misses
            ));
        } else {
            p.state.motion.update(next.center(), false, p.yaw, p.pitch);
        }
        p.yaw = 0.;
        p.pitch = 0;
        let vx = p.state.motion.vel.0;
        if vx.abs() >= 45. {
            p.state.escape = vx.signum();
        }
        self.count.matched += 1;
        p.state.target = next;
        p.state.misses = 0;
        self.target = Some(next);
        p.expected = (0., 0.);
        Ok(prompt)
    }
}
