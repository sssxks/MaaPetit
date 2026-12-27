use super::{
    super::{claim::Screen, cv::NEAREST},
    desktop::{Host, Result},
    detect::Scan,
    lane::{self, part},
    motion::Walk,
    options::Direction,
    orbit,
    path::Steering,
    pier::{self, Bypass},
    progress::Progress,
    recovery::Search,
    route::{self, Mode},
    runtime::{Image, Run},
    sand::{self, grid},
    tracking::{dist, priority},
};
fn direction(side: i8) -> Direction {
    if side > 0 {
        Direction::Ccw
    } else {
        Direction::Cw
    }
}
#[derive(Default)]
struct Course {
    stopped: u32,
    missing: u32,
    stable: u32,
    steering: Steering,
}
impl<H: Host> Run<H> {
    fn acquire(
        &mut self,
        mut f: Image<H>,
        recheck: bool,
        hits: &[super::Detection],
        bypass: bool,
    ) -> Result<bool> {
        let mut target = if self.opts.patrol_only {
            None
        } else {
            priority(hits.iter().copied())
        };
        let cautious = target.is_some_and(|t| t.id >= 5);
        if cautious {
            self.sneak(&f)?
        }
        let mut prompt = target.is_some() && !cautious && self.prompt(&f, true);
        if prompt {
            self.stop()?
        }
        let now = self.now();
        let can = !self.opts.patrol_only
            && !bypass
            && (cautious || recheck || prompt || now >= self.cooldown && !self.prompt_used);
        let fast = can && !prompt && target.is_some_and(|d| d.id <= 2) && !self.held;
        if !self.opts.patrol_only && !fast {
            self.status(&f, false, false)?
        }
        self.path.step(self.walk, now);
        if !can {
            return Ok(false);
        }
        if recheck {
            self.target = None;
            if cautious {
                self.prompt_used = false
            }
        }
        if let Some(t) = target {
            self.post_sweep = false;
            if let Some(s) = priority(
                hits.iter()
                    .copied()
                    .filter(|d| dist(d.center(), t.center()) > 45.),
            ) {
                self.sibling = if s.center().0 >= 640. { 1. } else { -1. }
            }
        } else if self.post_sweep {
            self.post_sweep = false;
            if self.sibling != 0. {
                if let Some((t, fresh)) = self.neighbor()? {
                    target = Some(t);
                    f = fresh;
                    prompt = self.prompt(&f, t.id < 5)
                }
            }
        }
        let Some(t) = target else { return Ok(false) };
        self.orbit.reset(now, false);
        self.pursue(t, f, Some(prompt), true, fast, false)?;
        self.terrain.reefs.clear();
        self.terrain.ocean = None;
        Ok(true)
    }
    pub fn oblique(&mut self) -> Result {
        self.level()?;
        let mut progress = Progress::new();
        let mut course = Course::default();
        let mut search = Search::default();
        let mut settled = 0.;
        let mut tick = 0u64;
        let mut cached = None;
        let mut ahead = false;
        let mut bypass = Bypass::default();
        let mut stamp = -999.;
        let mut seeking = false;
        let mut trace_at = 0.;
        while !self.done() {
            tick += 1;
            let f = self.oblique_frame()?;
            let previous = self.target.filter(|d| d.pose().is_some());
            let detour = bypass.started.is_some();
            let hits = if detour {
                vec![]
            } else {
                self.detect(
                    &f,
                    Scan {
                        locked: previous,
                        ..Default::default()
                    },
                )?
            };
            let segmented = !detour && (self.sand.pending() || self.opts.patrol_only);
            if segmented {
                self.segment(&f)?;
                if self.return_sand(&f, &mut search)? {
                    cached = None;
                    ahead = false;
                    seeking = false;
                    course = Default::default();
                    progress.reset();
                    continue;
                }
            }
            let before = self.results.catches;
            let now = self.now();
            if self.acquire(f.clone(), previous.is_some(), &hits, detour)? {
                search.reset();
                course = Default::default();
                cached = None;
                ahead = false;
                if self.results.catches > before || self.now() - now >= 2.5 {
                    progress = Progress::new()
                }
                continue;
            }
            if !segmented {
                self.segment(&f)?
            }
            let raw = self.terrain.ground.as_ref().unwrap().clone();
            let beach = lane::feet(&raw);
            if !seeking && search.looks == 0 && lane::seagrass(&raw) {
                self.retreat(&f, &raw)?;
                progress.reset();
                course = Default::default();
                bypass.started = None;
                ahead = false;
                cached = None;
                seeking = true;
                continue;
            }
            if seeking {
                let pier = self.coastal(&f)?;
                if beach && part(&raw, [72, 100, 248, 163], |v| v == 3) >= 0.10 {
                    let sea = lane::ocean(&self.cv, &raw, self.terrain.ocean.as_deref());
                    if route::plan(
                        &self.cv,
                        &raw,
                        self.sea(),
                        &[],
                        pier.as_deref(),
                        &sea,
                        false,
                    )
                    .is_some_and(|p| p.dry() && p.clear && !p.wall)
                    {
                        seeking = false;
                        search.reset();
                        self.trace("已离开海草坡，沿沙滩继续巡逻。");
                        continue;
                    }
                }
                seeking = !self.initial(&mut search, &raw, &f, pier.as_deref(), true)?;
                self.io.wait(0.18)?;
                continue;
            }
            if detour {
                if bypass.advance(self, &f, &raw, now)? {
                    ahead = false;
                    cached = None;
                    course.steering = Default::default();
                    progress.reset()
                }
                continue;
            }
            if self.coast.is_some()
                && (cached.is_none() || ahead || tick % 2 == 0 || search.looks != 0 || !beach)
            {
                cached = self.coastal(&f)?;
                let obstacle = cached.as_deref().and_then(pier::obstacle);
                ahead = obstacle.is_some();
                if let Some(p) = obstacle.filter(|_| search.looks == 0) {
                    self.stop()?;
                    self.sprint(&f, "detour")?;
                    if now < bypass.until {
                        self.io.wait(0.10)?;
                        continue;
                    }
                    self.orbit.reset(now, false);
                    self.dir.get_or_insert_with(|| direction(p.side()));
                    if bypass.start(self, cached.as_deref().unwrap(), &raw) {
                        course.stopped = 0;
                        course.missing = 0;
                        course.stable = 0;
                        continue;
                    }
                }
            }
            if beach {
                sand::heal(
                    &self.cv,
                    self.terrain.ground.as_mut().unwrap(),
                    f.pixels(),
                    cached.as_deref(),
                    self.terrain.ocean.as_deref(),
                )
            }
            let m = self.terrain.ground.as_deref().unwrap();
            let sea = lane::ocean(&self.cv, m, self.terrain.ocean.as_deref());
            let cruise = beach && search.looks == 0 && !ahead;
            if cruise
                && now >= self.path.grace
                && self.dir.is_some()
                && self
                    .heading
                    .reversed(m, self.sea(), sand::infer(m, &sea, true), now)
            {
                self.turnaround()?;
                cached = None;
                self.path = Default::default();
                course = Default::default();
                progress.reset();
                continue;
            }
            let rocks = &self.terrain.reefs;
            if cruise && !rocks.is_empty() {
                if let Some((keys, yaw)) = orbit::avoid(
                    rocks,
                    m,
                    self.sea(),
                    self.path.committed(),
                    self.path.offset(),
                ) {
                    self.orbit.reset(now, true);
                    if now - stamp >= 0.85 {
                        self.path.mark(now, Some(keys.side));
                        stamp = now
                    }
                    if self.dir.is_some() && self.path.trapped(now) {
                        self.escape_loop()?;
                        progress.reset();
                        course.steering = Default::default();
                        continue;
                    }
                    if yaw != 0. {
                        self.patrol_turn((yaw * 8.).round_ties_even() as i32)?
                    }
                    self.walk(keys)?;
                    course.stopped = 0;
                    if self.opts.debug && now >= trace_at {
                        trace_at = now + 1.5;
                        self.trace(&format!("近距礁石避障，偏转 {yaw:+.0}°。"))
                    }
                    self.io.wait(0.03)?;
                    continue;
                }
                if self.orbit.start(rocks, m, self.sea(), now) {
                    self.io.log("发现近岸礁石，绕行查看附近的虾、蟹和海胆。")
                }
            }
            if beach && search.looks == 0 {
                if let Some((keys, yaw)) = self.orbit.step(rocks, m, now) {
                    if yaw != 0. {
                        self.patrol_turn((yaw * 8.).round_ties_even() as i32)?
                    }
                    self.walk(keys)?;
                    if keys != Walk::STOP {
                        self.io.wait(0.02)?;
                        continue;
                    }
                    course.steering = Default::default()
                }
            }
            let m = self.terrain.ground.as_deref().unwrap();
            let rocks = &self.terrain.reefs;
            let plan = if beach {
                route::plan(
                    &self.cv,
                    m,
                    self.sea(),
                    rocks,
                    cached.as_deref(),
                    &sea,
                    ahead,
                )
            } else {
                None
            };
            let bearing = plan.as_ref().map_or(0., |p| {
                if !rocks.is_empty() && !p.wall {
                    (p.bearing + lane::deflect(rocks, 540., -f64::from(p.side), None))
                        .clamp(-58., 58.)
                } else {
                    p.bearing
                }
            });
            let pivot = plan
                .as_ref()
                .is_none_or(|p| !p.clear || bearing.abs() > 52.);
            if plan.is_none() || pivot && (search.looks != 0 || course.stopped >= 7) {
                self.stop()?;
                course.stable = 0;
                course.missing += 1;
                if search.looks == 0 && course.missing < 4 {
                    self.io.wait(0.07)?;
                    continue;
                }
                course.stopped = 0;
                self.orbit.reset(now, false);
                self.initial(&mut search, &raw, &f, cached.as_deref(), false)?;
                if search.looks == 0 {
                    cached = None;
                    course.missing = 0
                }
                progress.reset();
                course.steering = Default::default();
                self.io.wait(0.18)?;
                continue;
            }
            let p = plan.unwrap();
            course.missing = 0;
            if search.looks != 0 {
                course.stable += 1;
                if course.stable < 3 {
                    self.io.wait(0.07)?;
                    continue;
                }
            }
            self.dir.get_or_insert_with(|| direction(p.side));
            search.reset();
            if self.walk.forward <= 0 {
                settled = now + 0.45
            } else if now >= settled {
                let full = |shallow| {
                    self.cv.resize(
                        &grid(|i| m[i] == 1 || shallow && m[i] == 2),
                        320,
                        1,
                        (1280, 720),
                        NEAREST,
                    )
                };
                if progress.stalled(self, &f, &full(false), now, Some(&full(true))) {
                    progress.attempts += 1;
                    self.unstick(&f, progress.attempts)?;
                    progress.reset();
                    course.steering = Default::default();
                    continue;
                }
            }
            if pivot {
                self.stop()?;
                course.stopped += 1
            } else {
                course.stopped = 0;
                let keys = if p.camera.is_some() {
                    Walk {
                        forward: 1,
                        side: if p.strafe == p.side && (p.shallow || now < bypass.until) {
                            0
                        } else {
                            p.strafe
                        },
                    }
                } else if bearing.abs() >= 26. {
                    Walk::bearing(bearing)
                } else {
                    Walk::FORWARD
                };
                self.walk(if keys.forward < 0 {
                    Walk::FORWARD
                } else {
                    keys
                })?;
                self.sprint(&f, "cruise")?;
                if p.mode == Mode::Sand && bearing.abs() <= 24. {
                    self.path.cruising()
                }
            }
            let yaw = course
                .steering
                .yaw(p.camera.filter(|_| !pivot).unwrap_or(bearing), pivot);
            if yaw != 0 {
                self.patrol_turn(yaw)?
            }
            if self.opts.debug && now >= trace_at {
                trace_at = now + 2.;
                self.trace(&format!(
                    "贴沙巡航[{:?}] 偏角 {bearing:+.1}°，转镜 {yaw:+}，浅滩={}，停步={pivot}。",
                    p.mode, p.shallow
                ))
            }
            self.io.wait(if pivot { 0.05 } else { 0.008 })?
        }
        Ok(())
    }
}
