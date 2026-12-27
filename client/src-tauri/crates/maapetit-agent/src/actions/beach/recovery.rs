use super::{
    super::claim::Screen,
    desktop::{Host, Key, Result},
    detect::Scan,
    guard::BLOCKED,
    lane::{self, part},
    motion::Walk,
    path::wrap,
    pier::{obstacle, BACK},
    returning::{self, Hint},
    route,
    runtime::{Image, Run, Sight},
    sand::{infer, shrink},
    tracking::priority,
};
#[derive(Default)]
pub(super) struct Search {
    pub looks: u32,
    best: Option<Hint>,
    retry: f64,
}
impl Search {
    pub fn reset(&mut self) {
        self.looks = 0;
        self.best = None
    }
}
impl<H: Host> Run<H> {
    pub fn oblique_frame(&mut self) -> Result<Image<H>> {
        let f = self.frame(false)?;
        if self.blocked(&f)? {
            self.stop()?;
            return Err(BLOCKED.into());
        }
        Ok(f)
    }
    pub fn level(&mut self) -> Result {
        let mut prev = None;
        for _ in 0..5 {
            let f = self.oblique_frame()?;
            if !self.opts.patrol_only && !self.sand.pending() && self.prompt(&f, false) {
                self.stop()?;
                self.status(&f, false, false)?;
                if let Some(t) = priority(self.detect(&f, Scan::default())?) {
                    self.pursue(t, f, Some(true), false, false, false)?;
                    if self.done() {
                        return Ok(());
                    }
                    prev = None;
                    continue;
                }
            }
            let Some(y) = self.feet_row(&f) else {
                return Ok(());
            };
            if y >= 530 || prev.is_some_and(|p| y <= p) {
                return Ok(());
            }
            prev = Some(y);
            self.camera(0, -200)?;
            self.io.wait(0.12)?
        }
        Ok(())
    }
    pub fn return_sand(&mut self, f: &Image<H>, search: &mut Search) -> Result<bool> {
        let now = self.now();
        let was = self.sand.returning;
        self.sand.observe(
            self.terrain.ground.as_deref().unwrap(),
            (self.feet() * 192. / 720.).round_ties_even() as usize,
        );
        if !self.sand.returning && !self.sand.after {
            if !was && self.sand.align == 0 {
                return Ok(false);
            }
            self.stop()?;
            search.reset();
            if self.dir.is_some() && self.sand.align < 8 {
                if self.sand.wet > 0 {
                    self.sand.align += 1;
                    self.io.wait(0.055)?;
                    return Ok(true);
                }
                self.coastal(f)?;
                let yaw = returning::rejoin(
                    self.terrain.ground.as_deref().unwrap(),
                    &shrink(&self.cv, self.terrain.ocean.as_deref()),
                    self.sea(),
                );
                if yaw != 0 {
                    self.sand.align += 1;
                    self.camera(8 * yaw, 0)?;
                    self.io.wait(0.105)?;
                    return Ok(true);
                }
            }
            self.sand.align = 0;
            self.heading.arm();
            self.trace("已连续 3 帧确认回到沙滩，交回沿岸巡逻。");
            return Ok(false);
        }
        if self.sand.returning && (!was || self.sand.started.is_none()) {
            self.trace("已进入浅滩，优先回到沙滩再继续巡逻。");
            self.post_sweep = false;
            self.sibling = 0.;
            search.reset();
            self.orbit.reset(now, false)
        }
        let elapsed = now - *self.sand.started.get_or_insert(now);
        if elapsed > 30. {
            return Err("未找到可以安全返回的沙滩，停止巡逻以免反复绕行。".into());
        }
        if self.sand.after && self.sand.wet == 0 && (self.sand.dry > 0 || elapsed >= 0.45) {
            self.sand.after = false;
            self.sand.started = None;
            return Ok(false);
        }
        self.stop()?;
        self.sprint(f, "recovery")?;
        if self.sand.after || self.sand.dry > 0 {
            self.io.wait(0.055)?;
            return Ok(true);
        }
        let pier = self.coastal(f)?;
        let keys = returning::step(
            &self.cv,
            self.terrain.ground.as_deref().unwrap(),
            Some(f.pixels()),
            &shrink(&self.cv, self.terrain.ocean.as_deref()),
            &shrink(&self.cv, pier.as_deref()),
            &self.terrain.reefs,
            self.sea(),
        );
        if keys != Walk::STOP {
            self.pulse(keys, if keys == Walk::FORWARD { 0.22 } else { 0.16 })?
        } else if self.sand.turns < 24 {
            self.camera(if self.sea() == 1 { -240 } else { 240 }, 0)?;
            self.sand.turns += 1;
            self.io.wait(0.105)?
        } else {
            return Err("浅滩周围没有找到可通行的沙带，已停止寻岸。".into());
        }
        Ok(true)
    }
    pub fn retreat(&mut self, f: &Image<H>, m: &[u8]) -> Result {
        self.stop()?;
        self.sprint(f, "recovery")?;
        self.orbit.reset(self.now(), true);
        self.path = Default::default();
        let rear = [132, 151, 188, 178];
        if self
            .terrain
            .reefs
            .iter()
            .any(|d| d.rect[0] < 752. && d.rect[2] > 528. && d.rect[3] >= 565.)
            || part(m, rear, |v| v == 2) < 0.75
            || part(m, rear, |v| v == 1) > 0.
        {
            self.trace("海草坡后方没有安全退路，停步找沙滩。");
            return Ok(());
        }
        self.trace("海草坡前方是深海，停步后向后退一步找沙滩。");
        self.guarded(BACK, 0.32, false)?;
        Ok(())
    }
    fn shore_hint(&self, m: &[u8], f: &Image<H>, p: Option<&[u8]>, dry: bool) -> Option<Hint> {
        returning::hint(
            &self.cv,
            m,
            f.pixels(),
            &lane::ocean(&self.cv, m, self.terrain.ocean.as_deref()),
            &shrink(&self.cv, self.terrain.ocean.as_deref()),
            &shrink(&self.cv, p),
            dry,
        )
    }
    pub fn initial(
        &mut self,
        s: &mut Search,
        m: &[u8],
        f: &Image<H>,
        pier: Option<&[u8]>,
        dry: bool,
    ) -> Result<bool> {
        self.stop()?;
        if s.looks >= 12 {
            let best = s.best;
            s.reset();
            if let Some(v) = best {
                if self.probe_shore(v, dry)? {
                    return Ok(true);
                }
            }
            s.retry = self.now() + 12.;
            self.terrain.ground = None;
            self.terrain.ocean = None;
            self.terrain.reefs.clear();
            self.path = Default::default();
            self.trace("未找到安全的沙滩路线，停步观察，发现可走的沙滩后继续巡逻。");
            return Ok(false);
        }
        if s.looks == 0 {
            if self.now() < s.retry {
                return Ok(false);
            }
            self.trace(if dry {
                "海草坡附近寻找可走的沙滩。"
            } else {
                "前方未见可通行的海岸线，原地环视寻找海面和沙滩。"
            });
            self.sprint(f, "recovery")?
        }
        let step = if self.sea() == 1 { 30 } else { -30 };
        if let Some(mut hint) = self
            .shore_hint(m, f, pier, dry)
            .filter(|v| s.best.is_none_or(|prev| v.score > prev.score))
        {
            hint.yaw = wrap(s.looks as f64 * step as f64 + hint.yaw);
            s.best = Some(hint)
        }
        self.camera(8 * step, 0)?;
        s.looks += 1;
        Ok(false)
    }
    fn probe_shore(&mut self, h: Hint, dry: bool) -> Result<bool> {
        let mut dx = (h.yaw * 8.).round_ties_even() as i32;
        while dx != 0 {
            let step = dx.clamp(-240, 240);
            self.camera(step, 0)?;
            dx -= step;
            self.io.wait(0.06)?
        }
        self.trace(&format!(
            "环视发现{}，回转 {:+.0}° 后检查前方地面。",
            h.label, h.yaw
        ));
        for attempt in 0..3 {
            let f = self.oblique_frame()?;
            let p = self.coastal(&f)?;
            if p.as_deref().and_then(obstacle).is_some() {
                return Ok(false);
            }
            self.segment(&f)?;
            let m = self.terrain.ground.as_deref().unwrap();
            if lane::seagrass(m) {
                return Ok(false);
            }
            if lane::feet(m) {
                let sea = lane::ocean(&self.cv, m, self.terrain.ocean.as_deref());
                if let Some(plan) =
                    route::plan(&self.cv, m, self.sea(), &[], p.as_deref(), &sea, false)
                        .filter(|plan| !dry || plan.dry())
                {
                    if !plan.clear || plan.wall {
                        return Ok(false);
                    }
                    self.trace("已重新找到海岸线，恢复巡航。");
                    return Ok(true);
                }
            }
            if attempt == 2
                || self
                    .shore_hint(m, &f, p.as_deref(), dry)
                    .is_none_or(|v| v.yaw.abs() > 18.)
                || dry && part(m, [110, 85, 210, 138], |v| v == 1) >= 0.15
            {
                return Ok(false);
            }
            self.sprint(&f, "recovery")?;
            self.guarded(Walk::FORWARD, 0.32, false)?;
            self.io.wait(0.06)?
        }
        Ok(false)
    }
    pub fn unstick(&mut self, f: &Image<H>, n: u32) -> Result {
        self.sprint(f, "detour")?;
        let inland = if self.sea() == 1 { -1 } else { 1 };
        let (back, side, time, deg) = match n {
            1 => (0.65, inland, 0.8, 24),
            2 => (0.85, inland, 1.05, 32),
            _ => (0.95, -inland, 1., 28),
        };
        self.trace(&format!(
            "检测到码头/障碍卡点（第 {n} 次），退后 {back:.2}s → {}侧绕行 {time:.2}s 脱困。",
            if side < 0 { "左" } else { "右" }
        ));
        self.stop()?;
        if !self.guarded(BACK, back, true)? {
            return Ok(());
        }
        if n > 1 {
            self.tap(Key::Jump, 0.04)?;
            self.io.wait(0.10)?
        }
        if self.guarded(Walk { forward: 0, side }, time, true)? {
            self.patrol_turn(8 * deg * side as i32)?;
            self.io.wait(0.08)?
        }
        Ok(())
    }
    pub fn turnaround(&mut self) -> Result {
        self.stop()?;
        for i in 0..12 {
            self.patrol_turn(-120 * self.sea() as i32)?;
            self.io.wait(0.08)?;
            if i >= 3 {
                let f = self.frame(false)?;
                self.segment(&f)?;
                self.coastal(&f)?;
                let m = self.terrain.ground.as_deref().unwrap();
                if infer(
                    m,
                    &lane::ocean(&self.cv, m, self.terrain.ocean.as_deref()),
                    true,
                ) == self.sea()
                {
                    break;
                }
            }
        }
        Ok(())
    }
    pub fn neighbor(&mut self) -> Result<Option<Sight<H>>> {
        self.stop()?;
        let step = (48. * self.sibling).round_ties_even() as i32;
        self.sibling = 0.;
        for _ in 0..3 {
            self.camera(step, 0)?;
            self.io.wait(0.05)?;
            let f = self.oblique_frame()?;
            if let Some(t) = priority(self.detect(
                &f,
                Scan {
                    survey: true,
                    ..Default::default()
                },
            )?) {
                return Ok(Some((t, f)));
            }
        }
        self.camera(-3 * step, 0)?;
        self.io.wait(0.04)?;
        self.frame(false)?;
        Ok(None)
    }
    pub fn escape_loop(&mut self) -> Result {
        self.stop()?;
        if let Some(v) = self.path.rejoin().filter(|v| v.abs() >= 8.) {
            self.patrol_turn((v * 8.).round_ties_even() as i32)?;
            self.io.wait(0.06)?
        }
        if self.guarded(
            Walk {
                forward: 0,
                side: -self.sea(),
            },
            0.85,
            true,
        )? {
            self.path.step(self.walk, self.now());
            self.guarded(Walk::FORWARD, 1.55, true)?;
        }
        self.path.step(self.walk, self.now());
        self.path.escaped(self.now());
        Ok(())
    }
}
