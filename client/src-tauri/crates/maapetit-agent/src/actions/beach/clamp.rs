use super::super::claim::Screen;
use super::{
    desktop::{Host, Key, Result},
    detect::Scan,
    motion::Walk,
    runtime::{Image, Run, Sight},
    terrain::on_snow,
    tracking::dist,
    Detection, Point,
};

impl<H: Host> Run<H> {
    fn single(&self, f: &Image<H>) -> Option<Point> {
        self.icon.as_ref()?.detect(f.pixels(), false, true)
    }
    fn urchin_side(&self, f: &Image<H>, t: Detection) -> Option<i8> {
        let (x, y) = t.center();
        let dx = x - 640.;
        let scale = self.io.scale();
        if !(60.0..=235.).contains(&dx.abs())
            || !(self.feet() - 115. * scale..=self.feet() + 25. * scale).contains(&y)
        {
            return None;
        }
        let (u, v) = self.single(f)?;
        let drift = u - x;
        let max = if dx.abs() < 110. && drift * dx > 0. {
            85.
        } else {
            45.
        };
        ((u - 640.).abs() >= 100.
            && drift.abs() <= max
            && (55. * scale..=145. * scale).contains(&(y - v)))
        .then_some(dx.signum() as i8)
    }
    fn face_urchin(&mut self, f: Image<H>, t: Detection) -> Result<Option<Image<H>>> {
        let Some(side) = self.urchin_side(&f, t) else {
            return Ok(Some(f));
        };
        let fresh = self.frame(false)?;
        if self.blocked(&fresh)? || !self.prompt(&fresh, false) {
            return Ok(None);
        }
        let keys = Walk { side, forward: 0 };
        if self.urchin_side(&fresh, t) != Some(side)
            || on_snow(fresh.pixels(), t.center())
            || !self.lane(&fresh, keys, false)?
        {
            return Ok(Some(fresh));
        }
        self.pulse(keys, 0.075)?;
        self.io.wait(0.06)?;
        let fresh = self.frame(false)?;
        if self.blocked(&fresh)? {
            return Ok(None);
        }
        let (x, y) = t.center();
        Ok(self
            .single(&fresh)
            .filter(|(u, v)| {
                (u - x).abs() <= 115. && (v - (y - 95. * self.io.scale())).abs() <= 90.
            })
            .map(|_| fresh))
    }
    fn face_runner(&mut self, f: Image<H>, t: Detection) -> Result<Option<Image<H>>> {
        let feet = self.feet();
        let scale = self.io.scale();
        if t.center().1 < feet - 85. * scale {
            return Ok(Some(f));
        }
        let Some(icon) = self.single(&f) else {
            return Ok(Some(f));
        };
        if (icon.0 - 640.).abs() > 95.
            || icon.1 < feet - 140. * scale
            || (icon.0 - t.center().0).abs() > 145.
            || on_snow(f.pixels(), t.center())
        {
            return Ok(Some(f));
        }
        let keys = Walk {
            forward: -1,
            side: 0,
        };
        if !self.lane(&f, keys, false)? {
            return Ok(None);
        }
        let fresh = self.frame(false)?;
        if self.blocked(&fresh)? {
            return Ok(None);
        }
        let Some(check) = self
            .single(&fresh)
            .filter(|&p| dist(icon, p) <= 80. && p.1 >= feet - 140. * scale)
        else {
            return Ok(None);
        };
        self.pulse(keys, 0.075)?;
        self.io.wait(0.06)?;
        let fresh = self.frame(false)?;
        if self.blocked(&fresh)? {
            return Ok(None);
        }
        Ok(self
            .single(&fresh)
            .filter(|&p| dist(check, p) <= 105.)
            .map(|_| fresh))
    }
    pub fn clamp(&mut self, mut f: Image<H>, release: bool) -> Result<Option<Image<H>>> {
        let walk = self.walk;
        let running = !release && !self.held && walk != Walk::STOP;
        self.stop()?;
        if running {
            self.io.wait(0.045)?;
        }
        if let Some(d) = self.target.filter(|_| running && self.opts.continuous) {
            let aligned = if walk.forward > 0 && d.id == 3 {
                self.face_urchin(f, d)?
            } else if walk.forward >= 0 && d.id <= 2 {
                self.face_runner(f, d)?
            } else {
                Some(f)
            };
            let Some(frame) = aligned else {
                return Ok(None);
            };
            f = frame;
        }
        self.io.check()?;
        self.prompt_used = true;
        self.retry_at = f64::INFINITY;
        let held = self.held;
        if held {
            self.io.set(Key::Primary, false)?;
            self.held = false;
        } else if release {
            return Ok(None);
        } else if !self.io.tap(Key::Primary, 0.)? {
            self.retry_at = self.now() + 2.5;
            return Ok(None);
        }
        // Focus can change on button-up. Persist before the next guard.
        self.results.attempts += 1;
        self.checkpoint("running", "");
        self.io.log(&format!(
            "赶海第 {} 次出钳，{}，最后识别 {}。",
            self.results.attempts,
            if held { "松键" } else { "点按" },
            describe(self.target)
        ));
        self.io.check()?;
        Ok(Some(f))
    }
    pub fn confirm(&mut self, before: Image<H>, allow: bool) -> Result<Option<Sight<H>>> {
        let last = self.target.take();
        let now = self.now();
        self.expire(now);
        if self.results.pending.is_empty() {
            self.baseline = Some(before);
        }
        self.results.queue(now, self.pursuit, last.map(|t| t.id));
        self.next_status = now + 0.35;
        let n = self.results.attempts;
        let Some(t) = last.filter(|t| allow && t.id < 5) else {
            let reason = match last {
                None => "未锁定目标",
                Some(d) if d.id >= 5 => "该物种不复追",
                _ => "本轮不再复追",
            };
            self.io.log(&format!("第 {n} 钳复追跳过，{reason}。"));
            return Ok(None);
        };
        let min = self.opts.rechase;
        self.terrain.ocean = None;
        self.terrain.ground = None;
        for sample in 1..=2 {
            let f = self.frame(true)?;
            if self.blocked(&f)? || self.snow(&f, self.feet()) {
                self.io.log(&format!(
                    "第 {n} 钳复追第 {sample} 帧停止，界面遮挡或前方雪地。"
                ));
                return Ok(None);
            }
            let mut hits = self.detect(
                &f,
                Scan {
                    confidence: Some(min),
                    locked: Some(t),
                    ..Default::default()
                },
            )?;
            let total = hits.len();
            hits.retain(|d| {
                let (x, y) = d.center();
                d.id == t.id
                    && d.score >= min
                    && !on_snow(f.pixels(), (x, y))
                    && !(d.id == 3 && (650.0..=785.).contains(&x) && (310.0..=425.).contains(&y))
            });
            self.io.log(&format!(
                "第 {n} 钳复追第 {sample} 帧 +{:.0}ms，阈值 {:.0}%，可用框 {total}，同类候选 {}。",
                (self.now() - now) * 1000.,
                min * 100.,
                hits.len()
            ));
            let mut matched = t.associate(&hits, (0., 0.));
            if matched.is_none() && hits.len() == 1 && t.id <= 2 {
                let radius = if dist(hits[0].center(), (640., 420.)) <= 260. {
                    380.
                } else {
                    240.
                };
                matched = t.reacquire(&hits, radius);
            }
            let Some(hit) = matched else { continue };
            self.segment(&f)?;
            let pier = self.coastal(&f)?;
            let reason = if self.terrain.deep(hit.center()) {
                Some("深海")
            } else if self.terrain.inland(hit.center()) {
                Some("内陆")
            } else if !self.clear_of_pier(hit, pier.as_deref(), !self.overhead) {
                Some("码头")
            } else {
                None
            };
            if let Some(reason) = reason {
                self.io
                    .log(&format!("第 {n} 钳复追取消，目标位于{reason}。"));
                return Ok(None);
            }
            self.retry_at = now + 0.60;
            self.count.rechases += 1;
            self.io.log(&format!(
                "第 {n} 钳复追命中，继续追捕 {}。",
                describe(Some(hit))
            ));
            return Ok(Some((hit, f)));
        }
        self.io
            .log(&format!("第 {n} 钳复追结束，两帧均未匹配到原目标。"));
        Ok(None)
    }
}

pub(super) fn describe(target: Option<Detection>) -> String {
    let Some(d) = target else {
        return "无目标".into();
    };
    let names = [
        "虾",
        "蟹",
        "寄居蟹",
        "海胆",
        "贝壳",
        "海螯虾",
        "海螯虾正面",
        "螯龙虾",
        "螯龙虾正面",
        "螯龙虾举钳",
        "龙虾",
    ];
    let (x, y) = d.center();
    format!(
        "{}（{x:.0}, {y:.0}），置信度 {:.2}",
        names.get(d.id as usize).unwrap_or(&"未知"),
        d.score
    )
}
