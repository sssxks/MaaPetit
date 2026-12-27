use super::{
    super::claim::Screen,
    desktop::{Host, Result, Stop},
    edge::BAND,
    motion::Walk,
    progress::{motion, Clock, Progress},
    reef::Leg,
    runtime::{Image, Run},
    shore::{self, count, ratio},
    survey::Sighting,
};
use petit_game::Turn;
const BACK: [usize; 4] = [585, 465, 695, 600];
const RETREAT: Walk = Walk {
    forward: -1,
    side: 0,
};
impl<H: Host> Run<H> {
    fn rejoin(&mut self) -> Result {
        self.view(0, true, false)?;
        self.post_sweep = false;
        self.sibling = 0.;
        Ok(())
    }
    pub fn contour(&mut self) -> Result {
        let f = self.route_frame()?;
        self.sprint(&f, "align")?;
        self.trace(if self.opts.patrol_only {
            "启用海钓外沿巡线。"
        } else {
            "启用海钓外沿巡线，每行进约 5 秒停步，从正前方向浅滩扫视约 1 秒。"
        });
        self.view(0, true, true)?;
        while !self.done() {
            let sight = match self.follow() {
                Err(Stop::RouteLost(reason)) if self.opts.continuous => {
                    self.stop()?;
                    self.count.retries += 1;
                    let delay = [1, 3, 8, 15, 30][(self.count.retries - 1).min(4) as usize];
                    self.io
                        .log(&format!("{reason} {delay} 秒后重新寻岸，保留当前收获。"));
                    self.io.wait(delay as f64)?;
                    self.io.check()?;
                    self.route_frame()?;
                    self.empty_hint = None;
                    self.view(0, true, false)?;
                    continue;
                }
                other => other?,
            };
            let before = self.results.catches.saturating_sub(self.post_sweep as u32);
            let side = if self.sea() < 0 { -1 } else { 1 };
            if sight.is_none() && self.post_sweep {
                self.stop()?;
                self.view(0, false, false)?;
                self.after_harvest(side, before)?;
                if self.done() {
                    return Ok(());
                }
                self.rejoin()?;
                continue;
            }
            let chased = if let Some(s) = &sight {
                self.stop()?;
                self.pursue(s.target, s.frame.clone(), None, false, true, !s.level)?;
                if !s.level && before < self.results.catches && !self.done() {
                    self.view(0, false, false)?
                }
                true
            } else {
                self.survey(side, None)?
            };
            if chased {
                self.after_harvest(side, before)?;
                if self.done() {
                    return Ok(());
                }
                if sight.as_ref().is_none_or(|s| s.level) || before < self.results.catches {
                    self.rejoin()?
                }
            }
            self.empty_hint = sight
                .filter(|_| self.results.catches == before)
                .map(|s| s.target);
            self.hint_after = self.now() + 1.5;
        }
        Ok(())
    }
    fn follow(&mut self) -> Result<Option<Sighting<H>>> {
        let mut progress = Progress::new();
        let mut clock = Clock::default();
        let mut bearing = 0.;
        let mut last: Option<Image<H>> = None;
        let (mut missing, mut pivots, mut deck_checks, mut failed) = (0, 0, 0, 0);
        let (mut left_reef, mut near_pier) = (false, false);
        let mut pier_hold = 0;
        let mut held = None;
        let mut boost = 0.;
        loop {
            let f = self.route_frame()?;
            let snow = self.snow(&f, 420.);
            if snow {
                self.stop()?;
                clock.since = None
            }
            let now = self.now();
            if !self.opts.patrol_only {
                self.status(&f, false, false)?
            }
            let pier = self.route_masks(&f)?;
            self.terrain.ground = None;
            let water = self.water(&f, &pier)?;
            let amount = ratio(&water, BAND);
            if self.dir.is_none() {
                self.dir = shore::side(&water)
            }
            let side = self.sea();
            if let Some(ticks) = shore::pier_hold(&pier) {
                held = Some(pier.clone());
                pier_hold = ticks
            } else if pier_hold > 0 {
                pier_hold -= 1
            } else {
                held = None
            }
            let deck = ratio(&pier, [590, 390, 690, 460]) >= 0.55;
            let watch = self.watch(
                &f,
                held.as_deref().unwrap_or(&pier),
                false,
                !self.opts.patrol_only,
            )?;
            if deck {
                self.stop()?;
                clock.since = None;
                deck_checks += 1;
                if deck_checks > 2 || ratio(self.deep_sea(), BACK) > 0.05 {
                    return Err("码头桥面没有安全退路，已停步。".into());
                }
                self.sprint(&f, "detour")?;
                self.guarded(RETREAT, 0.28, false)?;
                progress.reset();
                continue;
            }
            deck_checks = 0;
            if watch.sight.is_some() {
                return Ok(watch.sight);
            }
            if self.post_sweep && held.is_none() && !snow {
                return Ok(None);
            }
            if held.is_some() && !near_pier {
                self.trace("俯视巡线发现码头，暂停侧看，沿码头外缘绕行。")
            }
            near_pier = held.is_some();
            let plan = self
                .dir
                .filter(|_| amount >= 0.03 || near_pier)
                .and_then(|d| shore::plan(&self.cv, &water, d, held.as_deref(), now < boost));
            let Some(angle) = plan else {
                self.stop()?;
                clock.since = None;
                last = None;
                progress.reset();
                missing += 1;
                if missing > 12 {
                    return Err(Stop::RouteLost("俯视寻岸未找到可通行路线，停止以免打转。"));
                }
                self.sprint(&f, "recovery")?;
                if missing <= 2 && !snow {
                    match self.probe_outer(&water, pier)? {
                        Leg::Target(t) => return Ok(Some(t)),
                        Leg::Clear => continue,
                        _ => {}
                    }
                }
                let check = if side < 0 { -450 } else { 450 };
                if missing >= 3 && !near_pier && amount < 0.03 {
                    if failed == 1 {
                        self.orient(-check)?
                    }
                    let found = if failed < 2 {
                        let label = match side {
                            -1 => "left",
                            1 => "right",
                            _ => "None",
                        };
                        self.detail(&format!(
                            "赶海开始第 {} 次平视寻岸，海侧 {label}。",
                            failed + 1
                        ));
                        self.find_outer()?
                    } else {
                        Leg::Blocked
                    };
                    match found {
                        Leg::Target(t) => return Ok(Some(t)),
                        Leg::Blocked => {
                            if !left_reef {
                                match self.leave_reef()? {
                                    Leg::Target(t) => return Ok(Some(t)),
                                    Leg::Clear => {
                                        left_reef = true;
                                        failed = 0;
                                        bearing = 0.;
                                        pivots = 0;
                                        continue;
                                    }
                                    _ => {}
                                }
                            }
                            return Err(Stop::RouteLost(if failed >= 2 {
                                "连续两次寻岸未能前进或找回巡线，已停步。"
                            } else {
                                "平视环扫未确认可通行的深海方向，已停步。"
                            }));
                        }
                        Leg::Clear | Leg::Sand => {
                            match self.approach_outer(matches!(found, Leg::Sand))? {
                                Leg::Target(t) => return Ok(Some(t)),
                                Leg::Clear => failed = 0,
                                _ => failed += 1,
                            }
                            bearing = 0.;
                            pivots = 0;
                            continue;
                        }
                    }
                }
                self.orient(check)?;
                self.io.wait(0.11)?;
                continue;
            };
            missing = 0;
            let turn = Turn::contour(side < 0, angle, bearing);
            let dx = if snow {
                240 * side as i32
            } else {
                turn.yaw_delta
            };
            bearing = angle;
            if let Some(prev) = last.filter(|_| clock.since.is_some()) {
                clock.observe(
                    now,
                    motion(&self.cv, prev.pixels(), f.pixels(), side, self.deep_sea()),
                );
                if clock.elapsed >= 1. {
                    self.count.retries = 0
                }
            }
            last = Some(f.clone());
            if snow || turn.pivot {
                self.stop()?;
                pivots += 1;
                if pivots > 16 {
                    return Err(Stop::RouteLost("沿岸转向未能收敛，已停步。"));
                }
                self.patrol_turn(dx)?;
                self.io.wait(0.085)?;
                progress.reset();
                continue;
            }
            pivots = 0;
            if self.walk.forward > 0
                && progress.stalled(self, &f, self.deep_sea(), now, Some(&water))
            {
                progress.attempts += 1;
                if progress.attempts > 3 {
                    return Err(Stop::RouteLost("沿岸巡线持续受阻，已停步。"));
                }
                self.stop()?;
                self.sprint(&f, "detour")?;
                clock.since = None;
                if ratio(self.deep_sea(), BACK) <= 0.05
                    && held.as_ref().is_none_or(|p| count(p, BACK) == 0)
                {
                    self.guarded(RETREAT, 0.25, false)?;
                    if watch.blocked && !near_pier {
                        if let Some(t) = self.flank(side)? {
                            return Ok(Some(t));
                        }
                    }
                }
                boost = self.now() + 3.5;
                progress.reset();
                bearing = 0.;
                continue;
            }
            failed = 0;
            left_reef = false;
            if clock.elapsed >= 5.
                && !self.opts.patrol_only
                && !near_pier
                && now >= self.cooldown
                && angle.abs() < 28.
                && self.walk.forward > 0
                && !watch.blocked
                && now >= boost
            {
                return Ok(None);
            }
            let since = if self.walk.forward > 0 {
                now
            } else {
                self.now()
            };
            self.walk(Walk::FORWARD)?;
            self.sprint(&f, if near_pier { "detour" } else { "cruise" })?;
            self.path.step(self.walk, now);
            if dx != 0 {
                self.camera(dx, 0)?
            }
            if !near_pier {
                clock.since = Some(since)
            }
            self.io.wait(0.045)?;
        }
    }
}
