mod road;
mod track;
use super::{
    desktop::Desktop,
    light::Sun,
    line,
    swing::Chop,
    yaw::{self, Yaw},
    Host, Progress, Result, Stop,
};
use petit_game::AimCamera;
use road::{Reason, Road, Scene};
use track::{pitch, Target, Track};

#[derive(Default)]
struct Motion {
    camera: AimCamera,
    tiles: Option<Vec<(f64, f64)>>,
    good: u32,
    bad: u32,
    pixels: f64,
}
fn tile_shift(prev: &[(f64, f64)], cur: &[(f64, f64)], dir: f64) -> Option<f64> {
    let usable = |x: f64| x > 50. && x < 1230. && (x <= 495. || x >= 785.);
    let need = if dir == 0. { 2 } else { 1 };
    let mut best = None;
    for &(x, _) in prev.iter().filter(|t| usable(t.0)) {
        for &(y, _) in cur {
            let d = y - x;
            if d.abs() > 130. || d * dir > 8. {
                continue;
            }
            let (mut n, mut err, mut sum) = (0, 0., 0.);
            for &(a, p) in prev {
                if !usable(a) || !usable(a + d) {
                    continue;
                }
                let dist = |x: f64| (x - a - d).abs();
                let (b, _) = *cur.iter().min_by(|l, r| dist(l.0).total_cmp(&dist(r.0)))?;
                if dist(b) <= 16. {
                    n += 1;
                    err += dist(b);
                    sum += (b - a) * 100. / pitch(p);
                }
            }
            if n >= need {
                let rank = (n, -err, -d);
                if best.is_none_or(|(k, _)| rank > k) {
                    best = Some((rank, sum / n as f64));
                }
            }
        }
    }
    best.map(|(_, s)| s)
}
impl Motion {
    fn observe(&mut self, bgr: &[u8], r: Option<&Road>, tr: &mut Track, dir: f64) {
        let tiles: Vec<_> = r
            .into_iter()
            .flat_map(|r| {
                r.tiles
                    .iter()
                    .filter(|t| t.full && t.side == 1)
                    .map(|t| (t.x, r.y + r.k * (t.x.trunc() - 640.) - 67.))
            })
            .collect();
        let mut dx = self.camera.observe(bgr)[0];
        if let Some(prev) = self.tiles.replace(tiles) {
            let shift = tile_shift(&prev, self.tiles.as_ref().unwrap(), dir);
            if let Some(d) = shift
                .filter(|d| (dx - d).abs() > 12. && (dx.abs() < 12. || dx * dir > 0.) || dx == 0.)
            {
                dx = d;
            }
            if shift.is_none() && dx == 0. {
                self.bad += 1;
            } else {
                self.good += 1;
                self.pixels += dx.abs();
                tr.moved(-dx);
            }
        }
    }
}

struct Move {
    from: f64,
    estimate: f64,
    time: f64,
    turn: f64,
}
struct Turn {
    old: Track,
    index: usize,
    k: i32,
    failures: u32,
}
#[derive(Default)]
struct Control {
    facing: Option<&'static str>,
    lost: u32,
    align: u32,
    stuck: u32,
    corner: u32,
    wait: u32,
    rail: f64,
    skew: f64,
    flips: u32,
    walked: f64,
    no_tile: f64,
    last: u32,
}
struct Route<'a, 's> {
    h: &'a Desktop<'s>,
    stats: &'a mut Progress,
    dir: i32,
    track: Track,
    yaw: Yaw,
    light: Sun,
    motion: Motion,
    control: Control,
    pending: Option<Turn>,
    movement: Option<Move>,
    speed: f64,
    vertical: f64,
    chop: &'a Chop,
}

impl Route<'_, '_> {
    fn observe(&self) -> Result<Option<Road>> {
        let f = self.h.capture().ok_or(Stop::MissingFrame)?;
        Ok(Scene::new(f.bgr()).see())
    }
    fn reset(&mut self) {
        self.motion = Motion::default();
        self.movement = None;
    }
    fn cost(&self, key: &str) -> f64 {
        match (self.control.facing, key) {
            (None, _) => 0.,
            (Some(a), b) if a == b => 0.,
            (Some("forward"), "backward") | (Some("backward"), "forward") => 0.135,
            (Some("left"), "right") | (Some("right"), "left") => 0.10,
            _ => 0.05,
        }
    }
    fn vertical(&mut self, d: f64, min: f64, max: f64) -> Result<bool> {
        let key = if d >= 0. { "forward" } else { "backward" };
        let turn = self.cost(key);
        let time = (turn + 0.08 + (d.abs() - 12.).max(0.) / self.vertical)
            .min(max)
            .max(min)
            .max(turn + 0.16);
        self.h.hold(key, time)?;
        self.control.facing = Some(key);
        Ok(turn > 0.)
    }
    fn walk(&mut self, mut d: f64) -> Result {
        let h = self.h;
        let sign = self.dir as f64;
        if d * sign > 0. {
            for t in self.track.tiles.iter().filter(|t| t.hits < 2 && !t.done) {
                let f = self.track.fwd(t.at);
                if f > 150. {
                    d = sign * d.abs().min(f - 110.);
                }
            }
        }
        let key = if d >= 0. { "right" } else { "left" };
        let turn = self.cost(key);
        let dist = d.abs();
        let (dur, mut moved) = if dist < 25. {
            (turn + 0.06, dist.min(12.))
        } else {
            (turn + 0.08 + (dist - 25.) / self.speed, dist)
        };
        self.motion.good = 0;
        self.motion.bad = 0;
        self.motion.pixels = 0.;
        let from = self.track.pos;
        let start = h.now();
        if dur >= 0.2 {
            h.pressed(key, || {
                let mut poll: f64 = 0.;
                loop {
                    let left = dur - (h.now() - start);
                    if left <= 0. {
                        break;
                    }
                    if left <= (poll + 0.02).max(0.08) {
                        h.wait(left)?;
                        break;
                    }
                    h.check()?;
                    let t = h.now();
                    if let Some(f) = h.capture() {
                        let road = Scene::new(f.bgr()).see();
                        self.motion
                            .observe(f.bgr(), road.as_ref(), &mut self.track, d.signum());
                    }
                    poll = h.now() - t;
                    let rest = (0.1 - poll).min(dur - (h.now() - start));
                    if rest > 0.005 {
                        h.wait(rest)?;
                    }
                }
                Ok(())
            })?;
        } else {
            h.hold(key, dur)?;
        }
        let time = if dur >= 0.2 { h.now() - start } else { dur };
        if time > dur + 0.02 && dist >= 25. {
            moved += self.speed * (time - dur);
        }
        self.movement = Some(Move {
            from,
            estimate: moved * d.signum(),
            time,
            turn,
        });
        self.control.facing = Some(key);
        h.wait(0.06)
    }
    fn learn(&mut self) {
        let Some(m) = self.movement.take() else {
            return;
        };
        let moved = (self.track.pos - m.from).abs();
        let vo = &self.motion;
        if vo.bad > 0 {
            let add = if vo.good > 0 {
                (vo.pixels / vo.good as f64 * vo.bad as f64).min(m.estimate.abs() * 1.2 - moved)
            } else {
                m.estimate.abs() - moved
            };
            self.track.moved(m.estimate.signum() * add.max(0.));
            return;
        }
        self.control.stuck = if m.time >= 0.1 && moved < 4. {
            self.control.stuck + 1
        } else {
            0
        };
        if m.time >= 0.35 && moved >= 0.6 * m.estimate.abs() {
            let sample = (moved - 25.) / (m.time - 0.08 - m.turn).max(0.05);
            self.speed = (0.7 * self.speed + 0.3 * sample)
                .clamp(self.speed * 0.85, self.speed * 1.15)
                .clamp(120., 500.);
        }
    }
    fn quarter(&mut self, k: i32) -> Result {
        self.yaw.quarter(self.h, k, |f| {
            line::grid_skew(f.bgr(), self.light)
                .or_else(|| Scene::new(f.bgr()).see().map(|r| r.skew()))
        })?;
        let keys = ["right", "forward", "left", "backward"];
        if let Some(i) = keys.iter().position(|&s| Some(s) == self.control.facing) {
            self.control.facing = Some(keys[(i as i32 + k).rem_euclid(4) as usize]);
        }
        self.reset();
        Ok(())
    }
    fn steer(&self, skew: f64, local: Option<f64>) -> Result<i32> {
        let scale = self.yaw.scale().or(local);
        let dx = scale.map_or_else(
            || (skew * 8.).clamp(-80., 80.),
            |s| (skew * 0.8).clamp(-35., 35.) * s,
        );
        let min = scale.map_or(12., |s| s.round_ties_even().clamp(6., 16.));
        let dx = (skew.signum() * dx.round_ties_even().abs().max(min)) as i32;
        yaw::drag(self.h, dx)?;
        Ok(dx)
    }
    fn align(&mut self) -> Result<Option<Road>> {
        let (mut last, mut local, mut road) = (None, None, None);
        for _ in 0..6 {
            self.h.check()?;
            road = self.observe()?;
            let Some(sk) = road.as_ref().map(Road::skew) else {
                break;
            };
            if let Some((prev, dx)) = last {
                let step = yaw::delta(prev, sk, dx);
                self.yaw.record(dx, step);
                let est = dx as f64 / step;
                if step.abs() >= 1.5 && (1.0..=80.).contains(&est) {
                    local = Some(est);
                }
            }
            if sk.abs() <= 1. {
                break;
            }
            last = Some((sk, self.steer(sk, local)?));
        }
        self.reset();
        Ok(road)
    }
    fn start(&mut self) -> Result {
        let h = self.h;
        h.equip(None)?;
        yaw::top(h, 4, 180)?;
        let mut frame = h.capture().ok_or(Stop::MissingFrame)?;
        h.walking()?;
        for _ in 0..4 {
            let scene = Scene::new(frame.bgr());
            if scene.see().is_some_and(|r| {
                h.log(&format!(
                    "起点道路采样 {} 点，识别到 {} 块砖，最大宽度 {} 像素。",
                    r.points,
                    r.tiles.len(),
                    r.tiles.iter().map(|t| t.width).max().unwrap_or(0)
                ));
                r.k.atan().to_degrees().abs() <= 14.
                    && r.end(self.dir).x.is_some_and(|x| (x - 640.).abs() >= 150.)
            }) {
                break;
            }
            if scene.forward() {
                self.quarter(-self.dir)?;
                break;
            }
            if line::grid_skew(frame.bgr(), self.light).is_none_or(|a| a.abs() <= 4.) {
                break;
            }
            self.yaw
                .align(h, 6, |f| line::grid_skew(f.bgr(), self.light))?;
            frame = h.capture().ok_or(Stop::MissingFrame)?;
        }
        let r = self.align()?.ok_or(Stop::NoStartLine)?;
        self.track.observe(&r, 0);
        let ts = &mut self.track.tiles;
        if let (Some(a), Some(b)) = (
            ts.iter().rev().find(|t| t.at < -60.).map(|t| t.at),
            ts.iter().find(|t| t.at > 60.).map(|t| t.at),
        ) {
            let mut gaps: Vec<_> = ts
                .windows(2)
                .filter(|p| p[0].at != a || p[1].at != b)
                .map(|p| p[1].at - p[0].at)
                .collect();
            if gaps.len() >= 2 {
                gaps.sort_by(f64::total_cmp);
                let p = gaps[gaps.len() / 2];
                let mid = (a + b) / 2.;
                if (b - a - 2. * p).abs() <= 0.15 * p && mid.abs() <= 80. {
                    ts.push(Target {
                        at: mid,
                        hits: 2,
                        first: 0.,
                        inferred: true,
                        done: false,
                    });
                    ts.sort_by(|a, b| a.at.total_cmp(&b.at));
                }
            }
        }
        let e = r.end(self.dir);
        if e.x
            .is_none_or(|x| (x - 640.).abs() < 150. && e.reason == Reason::Stop)
        {
            h.log("侧向平移：脚下的路没有往前延伸，请确认树的方向。");
            return Err(Stop::NoStartLine);
        }
        Ok(())
    }

    fn turn(&mut self, index: usize) -> Result {
        let k = -self.track.ends[index].turn * self.dir;
        let old = std::mem::replace(&mut self.track, Track::new(self.dir));
        self.pending = Some(Turn {
            old,
            index,
            k,
            failures: 0,
        });
        self.stats.corners += 1;
        self.control.walked = 0.;
        self.control.stuck = 0;
        self.h.log(&format!(
            "第 {} 个拐角，镜头{}转 90°。",
            self.stats.corners,
            if k < 0 { "左" } else { "右" }
        ));
        self.quarter(k)?;
        self.align().map(drop)
    }
    fn verify(&mut self, ok: bool) -> Result {
        if ok {
            self.pending = None;
            return self.h.wait(0.02);
        }
        let Some(mut pending) = self.pending.take() else {
            return Ok(());
        };
        pending.failures += 1;
        if pending.failures < 3 {
            self.pending = Some(pending);
            return self.h.wait(0.2);
        }
        self.stats.corners -= 1;
        self.control.stuck = 0;
        self.h
            .log("转弯后连续三帧脚下的路都没往前延伸，镜头转回来。");
        self.quarter(-pending.k)?;
        self.track = pending.old;
        if (self.track.ends[pending.index].at - self.track.pos).abs() <= 64. {
            self.track.veto(pending.index);
        }
        self.control.walked = self.track.walked;
        self.align().map(drop)
    }
    fn return_to_road(&mut self) -> Result {
        let mut prev: Option<f64> = None;
        for _ in 0..6 {
            self.h.check()?;
            let Some(d) = self.observe()?.map(|r| r.y - 450.) else {
                self.vertical(-60., 0.18, 0.35)?;
                self.h.wait(0.12)?;
                prev = None;
                continue;
            };
            if let Some(p) = prev.filter(|&p| p.abs() >= 30. && p * (d - p) > 0.) {
                let ratio = ((p - d) / p).abs().clamp(0.5, 2.);
                self.vertical = (self.vertical * (0.5 + 0.5 * ratio)).clamp(140., 400.);
            }
            if d.abs() <= 20. {
                return Ok(());
            }
            prev = (!self.vertical(-d, 0.06, 0.5)?).then_some(d);
            self.h.wait(0.12)?;
        }
        self.h.log("回到路上失败。");
        Ok(())
    }
    fn chop(&mut self, index: usize) -> Result {
        let h = self.h;
        self.control.stuck = 0;
        self.control.align = 0;
        h.hold("forward", 0.2)?;
        self.control.facing = Some("forward");
        let mut min = 0.22;
        let mut last: Option<f64> = None;
        let mut f = loop {
            h.wait(0.12)?;
            let f = h.capture().ok_or(Stop::MissingFrame)?;
            let Some(off) = Scene::new(f.bgr()).see().map(|r| r.y - 450.) else {
                break f;
            };
            if (35.0..=95.).contains(&off) {
                break f;
            }
            if last.is_some_and(|p| (p - off).abs() < 5.) {
                min += 0.08;
            }
            self.vertical(60. - off, min, 0.40)?;
            if last.is_some() {
                h.wait(0.12)?;
                break h.capture().ok_or(Stop::MissingFrame)?;
            }
            last = Some(off);
        };
        if self.control.facing != Some("forward") {
            h.hold("forward", 0.06)?;
            h.wait(0.08)?;
            f = h.capture().ok_or(Stop::MissingFrame)?;
        }
        self.chop.execute(h, f, &mut self.stats.eaten, None)?;
        self.control.facing = Some("forward");
        self.track.tiles[index].done = true;
        self.reset();
        self.stats.trees += 1;
        h.count(self.stats.trees, "points");
        self.control.last = self.stats.steps;
        h.log(&format!("已完成第 {} 处砍树点。", self.stats.trees));
        self.return_to_road()
    }
    fn decide(&mut self, road: Option<&Road>) -> Result<bool> {
        let h = self.h;
        let waits = std::mem::take(&mut self.control.wait);
        let sign = self.dir as f64;
        let stop = self.track.stop();
        let Some(r) = road else {
            self.control.lost += 1;
            if self.pending.is_some() {
                self.verify(false)?;
                return Ok(false);
            }
            if let Some(i) = stop {
                let e = &self.track.ends[i];
                let d = e.at - self.track.pos;
                if e.turn != 0 && (-60.0..=320.).contains(&(sign * d)) && self.control.lost <= 6 {
                    if d.abs() <= 44. {
                        self.control.lost = 0;
                        self.turn(i)?;
                    } else {
                        self.walk(d)?;
                    }
                    return Ok(false);
                }
            }
            if self.control.lost >= 4 {
                return Err(Stop::LineLost);
            }
            h.wait(0.2)?;
            return Ok(false);
        };
        self.control.lost = 0;
        let sk = r.skew();
        if sk.abs() > 1.5 {
            let flip = self.control.skew * sk < 0.;
            self.control.flips = if flip { self.control.flips + 1 } else { 0 };
            self.control.skew = sk;
            if self.control.flips < 3 {
                self.steer(if flip { sk * 0.5 } else { sk }, None)?;
                self.reset();
                return Ok(false);
            }
        }
        self.control.skew = 0.;
        self.control.flips = 0;
        let e = r.end(self.dir);
        let far = e.x.map(|x| (x - 640.) * sign);
        if self.pending.is_some() {
            self.verify(far.is_some_and(|d| d.abs() >= 150.) || e.reason == Reason::Edge)?;
            return Ok(false);
        }
        let dy = r.y - 450.;
        if dy.abs()
            > if self.control.rail * dy < 0. {
                40.
            } else {
                22.
            }
        {
            self.vertical(-dy, 0.06, 0.45)?;
            h.wait(0.08)?;
            self.reset();
            self.control.rail = dy;
            return Ok(false);
        }
        self.control.rail = 0.;
        if let Some(i) = self.track.target(stop) {
            let d = self.track.tiles[i].at - self.track.pos;
            if d.abs() <= 25.
                || self.control.align >= 4 && d.abs() <= 30.
                || self.control.stuck >= 2 && d.abs() <= 50.
            {
                self.chop(i)?;
                return Ok(false);
            }
            if d.abs() <= 60. {
                self.control.align += 1;
                if self.control.align > 6 {
                    self.track.tiles[i].done = true;
                    self.control.align = 0;
                    h.log("多次对不准砖，跳过这一块。");
                    return Ok(false);
                }
            }
            self.walk(d.clamp(-320., 320.))?;
            return Ok(false);
        }
        self.control.align = 0;
        if let Some(i) = stop {
            let stop = &self.track.ends[i];
            let d = stop.at - self.track.pos;
            if stop.turn == 0 {
                let onward = e.reason == Reason::Edge || far.is_some_and(|f| f > d * sign + 80.);
                if d * sign <= 160. && stop.seen >= 3 && !onward {
                    return Ok(true);
                }
                if onward && d * sign <= 160. {
                    self.walk(sign * 70.)?;
                } else if d * sign > 120. {
                    self.walk((d - sign * 100.).clamp(-320., 320.))?;
                } else if waits >= 3 {
                    self.walk(sign * 70.)?;
                } else {
                    self.control.wait = waits + 1;
                    h.wait(0.15)?;
                }
            } else if let Some(&(_, x)) = r
                .feet
                .iter()
                .find(|(k, _)| *k == stop.turn && d.abs() <= 126.)
            {
                if self.control.stuck >= 2 || (x - 640.).abs() <= 22. || self.control.corner >= 3 {
                    self.control.corner = 0;
                    self.turn(i)?;
                } else {
                    self.control.corner += 1;
                    self.track.ends[i].at = self.track.pos + x - 640.;
                    self.walk(x - 640.)?;
                }
            } else if d.abs() <= 22. {
                if self.control.corner >= 3 {
                    self.control.corner = 0;
                    self.turn(i)?;
                } else {
                    self.control.corner += 1;
                    self.walk(sign * 35.)?;
                }
            } else {
                let go = if d.abs() > 120. { d - sign * 60. } else { d };
                self.walk(go.clamp(-200., 200.))?;
            }
            return Ok(false);
        }
        self.control.corner = 0;
        let pos = self.track.pos;
        let dist = |x: f64| (x - pos).abs();
        let unsure = self
            .track
            .ends
            .iter_mut()
            .filter(|e| {
                e.seen < 2
                    && e.valid()
                    && e.turn != 0
                    && e.looks < 3
                    && (-150.0..=320.).contains(&((e.at - pos) * sign))
            })
            .min_by(|a, b| dist(a.at).total_cmp(&dist(b.at)));
        if let Some(end) = unsure {
            let d = end.at - pos;
            if d.abs() <= 22. {
                end.looks += 1;
                h.wait(0.15)?;
            } else {
                self.walk(d.clamp(-320., 320.))?;
            }
        } else {
            let step = if e.reason != Reason::Edge && far.is_none_or(|d| d < 320.) {
                (far.unwrap_or(0.) - 120.).max(70.)
            } else {
                220.
            };
            self.walk(step * sign)?;
        }
        Ok(false)
    }
    fn run(&mut self, budget: u32, limit: u32, on_move: bool) -> Result {
        self.start()?;
        let h = self.h;
        while self.stats.steps - self.control.last < budget {
            h.check()?;
            let Some(f) = h.patrol_frame(false)? else {
                yaw::top(h, 4, 180)?;
                self.track = Track::new(self.dir);
                self.pending = None;
                self.control = Control {
                    last: self.control.last,
                    ..Control::default()
                };
                self.reset();
                continue;
            };
            if h.vitality(&f) {
                return Err(Stop::Vitality);
            }
            let (f, n) = h.stamina(f, self.chop.eat, None)?;
            self.stats.eaten += n;
            if n > 0 {
                self.reset();
            }
            if on_move && self.movement.is_some() {
                h.pickup_walking(&f)?;
            }
            self.stats.steps += 1;
            let r = Scene::new(f.bgr()).see();
            let dir = self.movement.as_ref().map_or(0., |m| m.estimate.signum());
            self.motion
                .observe(f.bgr(), r.as_ref(), &mut self.track, dir);
            self.learn();
            if let Some(r) = &r {
                self.track.observe(r, self.stats.steps);
            }
            self.control.no_tile += (self.track.walked - self.control.walked).max(0.);
            self.control.walked = self.track.walked;
            if r.as_ref()
                .is_some_and(|r| r.tiles.iter().any(|t| t.side == 1))
            {
                self.control.no_tile = 0.;
            } else if self.control.no_tile > 3200. {
                return Ok(());
            }
            if self.decide(r.as_ref())? || limit > 0 && self.stats.trees >= limit {
                return Ok(());
            }
        }
        Err(Stop::Budget)
    }
}

pub(super) fn run(
    h: &Desktop<'_>,
    settings: &line::Plan,
    light: Sun,
    right: bool,
    stats: &mut Progress,
) -> Result {
    let dir = if right { -1 } else { 1 };
    h.log(if right {
        "白线路线 · 侧向平移：树在右侧，向左沿路走。"
    } else {
        "白线路线 · 侧向平移：树在左侧，向右沿路走。"
    });
    Route {
        h,
        stats,
        dir,
        track: Track::new(dir),
        yaw: Yaw::default(),
        light,
        motion: Motion::default(),
        control: Control::default(),
        pending: None,
        movement: None,
        speed: 300.,
        vertical: 250.,
        chop: &settings.chop,
    }
    .run(settings.budget, settings.limit, settings.on_move)
}
