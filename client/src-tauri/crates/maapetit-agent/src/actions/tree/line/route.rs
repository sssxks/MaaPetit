use super::super::Progress;
use super::*;

pub(in crate::actions::tree) struct Plan {
    pub chop: Chop,
    pub step: f64,
    pub budget: u32,
    pub limit: u32,
    pub on_move: bool,
    pub align: bool,
    pub ai: bool,
}

#[derive(Default)]
struct LegState {
    corner: Option<Branch>,
    adjustments: u32,
    end: Option<f64>,
    confirmed: bool,
    end_seen: bool,
    probes: u32,
    back: u32,
    hidden: u32,
    covered: bool,
    skip: i32,
    distance: f64,
    facing: i32,
    rail: Option<f64>,
}
impl LegState {
    fn update(&mut self, v: &View, d: f64) -> Option<Branch> {
        self.distance += d.max(0.);
        if self.distance >= 75. {
            self.skip = 0;
        }
        if let Some(b) = &mut self.corner {
            b.dy += d;
        }
        self.corner = track::corner(self.corner, v, self.skip);
        self.rail = v.rail;
        if v.ahead >= 40 {
            self.end = v.end.then_some(-(v.ahead as f64));
            self.end_seen |= v.end;
            self.probes = 0;
            self.back = 0;
            self.confirmed = false;
        } else if let Some(y) = &mut self.end {
            *y += d;
        }
        self.covered |= v.hidden;
        v.here(self.skip)
            .or_else(|| self.corner.filter(|b| (-40.0..=80.).contains(&b.dy)))
            .filter(|_| v.ahead < 40 || v.ahead_gap > 30)
    }
}

fn walk(h: &impl Host, key: &str, time: f64) -> Result {
    h.hold(key, time)?;
    h.wait(0.05)
}

pub(super) fn forward(h: &impl Host, time: f64, dx: f64) -> Result {
    let lateral = (0.8 * dx.abs() / 300.).min(0.26);
    if dx.abs() <= 14. || lateral < 0.04 {
        return walk(h, "forward", time);
    }
    let mut lat = lateral.min(time).max(0.08);
    if time - lat < 0.08 {
        lat = time;
    }
    h.pressed("forward", || {
        h.hold(key(dx.signum() as i32), lat)?;
        if time > lat {
            h.wait(time - lat)?;
        }
        Ok(())
    })?;
    h.wait(0.05)
}

struct Nav<'a, H: Host, R> {
    h: &'a H,
    reader: R,
    settings: &'a Plan,
    yaw: Yaw,
    leg: LegState,
    track: track::Track,
    speed: f64,
    progress: f64,
    chain: bool,
    probe: Option<(f64, View)>,
    stats: &'a mut Progress,
}
impl<H: Host, R: Reader<H::Frame>> Nav<'_, H, R> {
    fn turn(&mut self, k: i32) -> Result {
        if !self.settings.align {
            return Err(Stop::NeedsCamera);
        }
        self.yaw.quarter(self.h, k, |f| self.reader.skew(f, true))
    }
    fn start_view(&mut self, mut f: H::Frame, force: bool) -> Result<View> {
        let mut v = self.reader.read(&f, false);
        if (force || v.start().is_none())
            && v.rail
                .is_some_and(|x| (x - 640.).abs() > 70. && (x - 640.).abs() <= 170.)
            && (v.ahead >= 40 || v.behind >= 40 || v.resume.is_some())
        {
            center(self.h, &mut self.reader, 70., 0.)?;
            if let Some(next) = self.h.capture() {
                f = next;
            }
            v = self.reader.read(&f, false);
        }
        Ok(v)
    }
    fn startup(&mut self) -> Result {
        let h = self.h;
        h.equip(None)?;
        h.walking()?;
        if self.settings.align {
            yaw::top(h, 7, 200)?;
        }
        let mut f = h.capture().ok_or(Stop::MissingFrame)?;
        if self.settings.align {
            self.yaw.align(h, 7, |f| self.reader.skew(f, false))?;
            if let Some(next) = h.capture() {
                f = next;
            }
        }
        let view = self.start_view(f, false)?;
        let mut k = view.start();
        if k.is_none() && self.settings.align {
            k = view
                .branches
                .iter()
                .filter(|b| b.dy.abs() <= 95.)
                .min_by(|a, b| a.dy.abs().total_cmp(&b.dy.abs()))
                .map(|b| b.side);
            if k.is_none() && view.rail.is_none() && view.pixels >= 600 {
                self.turn(1)?;
                if let Some(f) = h.capture() {
                    k = self.start_view(f, false)?.start();
                }
                if k.is_none() {
                    self.turn(-1)?;
                }
            }
        }
        let Some(k) = k else {
            h.log("未在角色脚下找到白线。请站在路线起点的白线上，把镜头转到白线朝屏幕上方延伸、前方一段不被树冠挡住，再启动。");
            return Err(Stop::NoStartLine);
        };
        if k != 0 {
            self.turn(k)?;
            if let Some(f) = h.capture() {
                self.start_view(f, true)?;
            }
        }
        h.log("自动砍树已启动（白线路线，耕种土路 + 绿茵场白线）。");
        Ok(())
    }
    fn corner(&mut self, v: &View, b: Branch, dead: f64) -> Result {
        let h = self.h;
        if self.leg.adjustments < 2 && !(-14.0..=24.).contains(&b.dy) {
            self.leg.adjustments += 1;
            if b.dy < 0. {
                let t = (dead + (-b.dy - 21.).max(0.) / self.speed).clamp(0.08, 0.30);
                walk(h, "forward", t)?;
                self.progress = self.speed * (t - dead).max(0.) + 15.;
            } else {
                let t = (0.135 + (b.dy - 6.) / self.speed).clamp(0.14, 0.45);
                walk(h, "backward", t)?;
                self.progress = -self.speed * (t - 0.135);
                self.leg.facing = 0;
            }
        } else if b.jog {
            let sign = f64::from(b.side);
            let here = v.rail.unwrap_or(640.);
            let next = here + sign * 100.;
            let t = (((next - 640.).abs() - 25.) / 300.).clamp(0.05, 0.40);
            h.log("白线在脚下错开一格后继续向前（Z 字弯），横移一格接上。");
            h.hold(key(b.side), t)?;
            h.wait(0.10)?;
            let rail = settled(h, &mut self.reader, false, 2)?.and_then(|(_, v)| v.rail);
            let mut shift = -sign * (25. + 300. * t);
            if let Some(x) = rail {
                shift = x - if (x - next - shift).abs() <= (x - here - shift).abs() {
                    next
                } else {
                    here
                };
            }
            self.track.shift(shift, 0.);
            self.track.turn(0);
            self.leg = LegState {
                rail,
                skip: -b.side,
                facing: b.side,
                ..LegState::default()
            };
        } else {
            h.log("白线在脚下拐弯，镜头转 90° 让下一段朝前。");
            self.turn(b.side)?;
            if v.ahead < 40 && !v.hidden && v.here(b.side).is_none() {
                if let Some(f) = h.capture() {
                    let after = self.reader.read(&f, false);
                    if after.ahead >= 40
                        && after.behind < 40
                        && after.here(b.side).is_some()
                        && after.here(-b.side).is_none()
                    {
                        self.yaw = Yaw::default();
                        self.turn(-b.side)?;
                    }
                }
            }
            self.track.turn(b.side);
            self.leg = LegState {
                skip: b.side,
                ..LegState::default()
            };
        }
        self.stats.steps += 1;
        Ok(())
    }
    fn back(&mut self, mut gap: Option<i32>) -> Result {
        for _ in 0..3 {
            let Some(d) = gap.filter(|&d| d > 20) else {
                break;
            };
            self.leg.back += 1;
            walk(
                self.h,
                "backward",
                (0.135 + d as f64 / self.speed).clamp(0.14, 0.60),
            )?;
            self.progress -= d as f64;
            gap = settled(self.h, &mut self.reader, false, 2)?.and_then(|(_, v)| v.gap);
        }
        self.leg.facing = 0;
        self.leg.confirmed = true;
        self.leg.end = None;
        Ok(())
    }
    fn advance(&mut self, v: View, dead: f64, approach: Option<f64>) -> Result<bool> {
        let h = self.h;
        let leg = &mut self.leg;
        let hidden = v.resume.is_some() && v.ahead < 40;
        leg.hidden = if hidden { leg.hidden + 1 } else { 0 };
        let left = leg.end.is_some_and(|d| d < -25.) && v.under && !leg.confirmed;
        let corner = leg.corner.filter(|b| b.dy < -40.);
        if v.ahead >= 40 || left || corner.is_some() || hidden && leg.hidden <= 6 {
            let target = v
                .branches
                .iter()
                .map(|b| b.dy)
                .filter(|&dy| dy >= -(v.ahead as f64) - 37.5 && dy < -40.)
                .chain(approach)
                .chain(leg.end)
                .chain(corner.map(|b| b.dy))
                .max_by(f64::total_cmp);
            let cap = self.settings.step.max(0.45);
            let time = if let Some(d) = target {
                (dead + (-d - if d < -90. { 40. } else { 10. }) / self.speed).clamp(0.08, cap)
            } else if v.ahead >= 300 {
                cap
            } else {
                self.settings.step
            };
            forward(h, time, v.rail.unwrap_or(640.) - 640.)?;
            if dead == 0.08 && time >= 0.30 {
                self.probe = Some((time, v));
            }
            self.chain = true;
            self.progress = self.speed * (time - dead).max(0.) + 15.;
            self.stats.steps += 1;
            if self.settings.align && self.stats.steps % 10 == 0 {
                yaw::top(h, 1, 140)?;
            }
        } else if v.rail.is_some()
            && v.gap.is_some_and(|d| d > 20)
            && (v.capped || leg.probes >= 3)
            && leg.back < 3
        {
            self.back(v.gap)?;
            self.stats.steps += 1;
        } else if !leg.confirmed && leg.probes < 3 {
            leg.probes += 1;
            self.stats.steps += 1;
            walk(h, "forward", 0.30)?;
            self.progress = self.speed * (0.30 - dead) + 15.;
            if let Some((_, after)) = settled(h, &mut self.reader, false, 2)? {
                if after.rail.is_none() {
                    walk(h, "backward", 0.135 + 0.30 - dead)?;
                    self.progress -= self.speed * (0.30 - dead);
                    leg.facing = 0;
                    leg.confirmed = true;
                } else if !after.under && after.gap.is_some() && after.capped {
                    self.back(after.gap)?;
                }
            }
        } else {
            if self.settings.align && leg.covered && !leg.end_seen {
                self.stats.steps += 1;
                for k in [-1, 1] {
                    self.turn(k)?;
                    if let Some(f) = h.capture() {
                        let peek = self.reader.read(&f, false);
                        if peek.rail.is_some_and(|x| (x - 640.).abs() <= 70.) && peek.ahead >= 110 {
                            self.leg = LegState::default();
                            self.track.turn(k);
                            return Ok(false);
                        }
                    }
                    self.turn(-k)?;
                }
            }
            return Ok(true);
        }
        Ok(false)
    }
}

impl Plan {
    pub(in crate::actions::tree) fn desktop(
        mut self,
        h: &super::super::desktop::Desktop<'_>,
        light: Sun,
        stats: &mut Progress,
    ) -> Result {
        let load = |path: &str| {
            self.ai
                .then(|| Model::load(std::path::Path::new(path)))
                .flatten()
        };
        let reader = Vision {
            light,
            line: load("resource/model/inland/inland_seg.onnx"),
            tiles: load("resource/model/tree/chop_tile_seg.onnx"),
        };
        if self.ai && (reader.line.is_none() || reader.tiles.is_none()) {
            h.log("部分分割模型不可用，相应识别改用颜色和几何规则。");
        }
        self.ai = reader.tiles.is_some();
        self.run(h, reader, stats)
    }
    fn run<H: Host>(&self, h: &H, reader: impl Reader<H::Frame>, stats: &mut Progress) -> Result {
        Nav {
            h,
            reader,
            settings: self,
            yaw: Yaw::default(),
            leg: LegState::default(),
            track: track::Track::default(),
            speed: 260.,
            progress: 0.,
            chain: false,
            probe: None,
            stats,
        }
        .run()
    }
}
pub(super) fn delta(a: Option<f64>, b: Option<f64>) -> f64 {
    a.zip(b).map_or(0., |(a, b)| a - b)
}

impl<H: Host, R: Reader<H::Frame>> Nav<'_, H, R> {
    fn observe(&mut self, f: &mut H::Frame) -> Result<View> {
        let mut v = self.reader.read(f, true);
        if self.settings.align {
            let passes = if v.rows >= 60 && v.skew.is_some_and(|x| x.abs() > 5.) {
                3
            } else if v.rail.is_none()
                && v.pixels >= 600
                && self.reader.skew(f, true).is_some_and(|x| x.abs() > 10.)
            {
                4
            } else {
                0
            };
            if passes > 0 {
                self.yaw
                    .align(self.h, passes, |f| self.reader.skew(f, false))?;
                self.leg.rail = None;
                self.probe = None;
                if let Some(next) = self.h.capture() {
                    *f = next;
                    v = self.reader.read(f, true);
                }
            }
        }
        if let Some((t, prev)) = self.probe.take() {
            if let Some(moved) = track::progress(&prev, &v, self.progress, delta(v.rail, prev.rail))
            {
                self.speed =
                    0.5 * (self.speed + ((moved - 15.) / (t - 0.08).max(0.05)).clamp(110., 360.));
                self.progress = moved;
            }
        }
        Ok(v)
    }
    fn backup(&mut self, t: Tile, f: &mut H::Frame) -> Result<Option<Tile>> {
        let time = (0.135 + (t.dy - 6.) / self.speed).clamp(0.16, 1.5);
        let d = -self.speed * (time - 0.135);
        self.track.clear(t);
        walk(self.h, "backward", time)?;
        self.h.wait(0.08)?;
        self.stats.steps += 1;
        self.leg = LegState {
            covered: self.leg.covered,
            end_seen: self.leg.end_seen,
            ..LegState::default()
        };
        let Some((next, v)) = settled(self.h, &mut self.reader, true, 3)? else {
            self.track.shift(0., d);
            return Ok(None);
        };
        *f = next;
        let target = v
            .near(t, t.dy + d, 65.)
            .unwrap_or(Tile { dy: t.dy + d, ..t });
        self.track.shift(target.dx - t.dx, target.dy - t.dy);
        self.leg.rail = v.rail;
        if v.rail.is_none() && v.pixels < 100 {
            return Ok(None);
        }
        if let Some(x) = v.rail.filter(|x| (x - 640.).abs() > 34.) {
            let (rail, k) = center(self.h, &mut self.reader, 34., 0.)?;
            self.leg.rail = rail;
            self.leg.facing = k;
            let shift = delta(rail, Some(x));
            self.track.shift(shift, 0.);
            return Ok(Some(Tile {
                dx: target.dx + shift,
                ..target
            }));
        }
        Ok(Some(target))
    }
    fn visit(&mut self, f: H::Frame, t: Tile, chain: bool) -> Result {
        let h = self.h;
        let facing = if chain { 0 } else { self.leg.facing };
        let (tile, outcome) = station(
            h,
            &mut self.reader,
            f,
            t,
            facing,
            chain,
            self.speed,
            &self.settings.chop,
            &mut self.stats.eaten,
        )?;
        match outcome {
            Err(Stop::NoTree) => {}
            Ok(()) | Err(Stop::Vitality) => {
                self.stats.trees += 1;
                h.count(self.stats.trees, "points");
            }
            Err(e) => return Err(e),
        }
        let (rail, k) = center(h, &mut self.reader, 45., 0.10)?;
        let dx = delta(rail, self.leg.rail);
        self.leg.rail = rail;
        self.leg.facing = k;
        let live = h.capture().map(|f| self.reader.read(&f, true));
        let dy = self.track.anchor(t, tile, dx, live);
        if let Some(y) = &mut self.leg.end {
            *y += dy;
        }
        self.stats.steps += 1;
        outcome
    }
    fn run(&mut self) -> Result {
        self.startup()?;
        let h = self.h;
        let cfg = self.settings;
        let (mut last, mut lost, mut off) = (0, 0, 0);
        let mut recent = Vec::new();
        while self.stats.steps - last < cfg.budget {
            h.check()?;
            let Some(f) = h.patrol_frame(false)? else {
                if cfg.align {
                    yaw::top(h, 4, 180)?;
                    self.yaw.align(h, 4, |f| self.reader.skew(f, false))?;
                }
                self.leg.rail = None;
                self.leg.facing = 0;
                self.probe = None;
                self.chain = false;
                self.progress = 0.;
                self.track.reset_position();
                continue;
            };
            if h.vitality(&f) {
                return Err(Stop::Vitality);
            }
            let (mut f, n) = h.stamina(f, cfg.chop.eat, None)?;
            self.stats.eaten += n;
            let chain = std::mem::take(&mut self.chain);
            if cfg.on_move && chain && n == 0 {
                h.pickup_walking(&f)?;
            }
            let mut v = self.observe(&mut f)?;
            let d = std::mem::take(&mut self.progress);
            let shift = delta(v.rail, self.leg.rail);
            let corner = self.leg.update(&v, d);
            let targets = self.track.update(&v, d, shift, cfg.ai);
            if v.rail.is_none() && corner.is_none() {
                if (v.resume.is_some() || v.hidden || self.leg.skip != 0) && self.leg.hidden < 6 {
                    self.leg.hidden += 1;
                    let t = self
                        .leg
                        .corner
                        .filter(|b| b.dy < -40.)
                        .map_or(cfg.step, |b| {
                            (0.08 + (-b.dy - 25.).max(0.) / self.speed)
                                .min(cfg.step)
                                .max(0.08)
                        });
                    walk(h, "forward", t)?;
                    self.progress = self.speed * (t - 0.08).max(0.) + 15.;
                } else {
                    lost += 1;
                    self.stats.lost += 1;
                    recent.retain(|s| *s + 12 > self.stats.steps);
                    recent.push(self.stats.steps);
                    if lost > 2 || recent.len() >= 6 {
                        return Err(Stop::LineLost);
                    }
                    walk(h, "backward", 0.255)?;
                    self.progress = -self.speed * 0.12;
                    self.leg.facing = 0;
                }
                self.stats.steps += 1;
                continue;
            }
            lost = 0;
            if v.rail.is_some_and(|x| (x - 640.).abs() > 34.) && corner.is_none() {
                if off < 3 {
                    off += 1;
                    let (rail, k) = center(h, &mut self.reader, 34., 0.)?;
                    if k != 0 {
                        self.leg.facing = k;
                    }
                    self.leg.rail = rail;
                    self.track.shift(delta(rail, v.rail), 0.);
                    continue;
                }
            } else {
                off = 0;
            }
            let mut ready = targets.ready;
            if ready.is_none() {
                if let Some(t) = targets.confirm {
                    h.wait(0.06)?;
                    if let Some(next) = h.capture() {
                        let view = self.reader.read(&next, true);
                        ready = self.track.confirm(t, &view);
                        if ready.is_some() {
                            v = view;
                            f = next;
                            self.leg.rail = v.rail;
                        }
                    }
                }
            }
            let mut refresh = chain;
            ready = ready.or(targets.hidden);
            if ready.is_none() {
                if let Some(t) = targets.behind {
                    ready = self.backup(t, &mut f)?;
                    if ready.is_none() {
                        continue;
                    }
                    refresh = false;
                }
            }
            let dead = if chain { 0.08 } else { 0.14 };
            if let Some(t) = ready {
                match self.visit(f, t, refresh) {
                    Err(Stop::NoTree) => continue,
                    result => result?,
                }
                last = self.stats.steps;
                if cfg.limit > 0 && self.stats.trees >= cfg.limit {
                    return Ok(());
                }
            } else if let Some(b) = corner {
                self.corner(&v, b, dead)?;
            } else if self.advance(v, dead, targets.approach)? {
                return Ok(());
            }
        }
        Err(Stop::Budget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tree::{settings, tests::Replay};
    use serde_json::{json, Value};
    struct Frames<'a>(Vec<&'a str>);
    impl Reader<u32> for Frames<'_> {
        fn read(&mut self, frame: &u32, _: bool) -> View {
            let code = self.0.get(*frame as usize - 2).copied().unwrap_or("end");
            if code == "lost" {
                return View {
                    capped: true,
                    ..View::default()
                };
            }
            let mut v = View {
                rail: Some(match code {
                    "off" => 699.,
                    "neg" => 583.,
                    "inL" => 710.,
                    "inR" => 570.,
                    _ => 640.,
                }),
                skew: Some(if code == "yaw" { 12. } else { 0. }),
                ahead: if matches!(code, "L" | "R" | "end" | "hidden") {
                    0
                } else {
                    225
                },
                behind: 130,
                end: code == "end",
                hidden: code == "hidden",
                pixels: 2000,
                under: true,
                rows: 180,
                capped: true,
                ..View::default()
            };
            if matches!(code, "left" | "right") {
                let side = if code == "left" { -1 } else { 1 };
                v.tiles.push(Tile {
                    dx: f64::from(side) * 110.,
                    dy: 0.,
                    side,
                    area: 2200,
                    left: 490,
                    right: 570,
                });
            }
            if matches!(code, "L" | "R") {
                v.branches.push(Branch {
                    side: if code == "L" { -1 } else { 1 },
                    dy: 0.,
                    reach: 200,
                    jog: false,
                });
            }
            v
        }
    }
    fn plan() -> Plan {
        settings(&json!({"align_camera":false,"line_detector":"cv","max_steps_without_tree":10,"chop_hold_s":3.5})).unwrap()
    }
    #[test]
    fn patrol_obeys_end_probes_and_aborts_before_unrequested_turns() {
        for (path, out, trees, steps, shots) in [
            ("road left inL inL inL road road", Ok(()), 1, 4, 33),
            ("road right inR inR inR road road", Ok(()), 1, 4, 33),
            ("road left road road road road", Ok(()), 1, 4, 34),
            ("road lost lost lost lost", Err(Stop::LineLost), 0, 2, 5),
            ("road L road", Err(Stop::NeedsCamera), 0, 0, 3),
            ("road R road", Err(Stop::NeedsCamera), 0, 0, 3),
            ("road end end", Ok(()), 0, 3, 12),
            ("road road off road neg", Ok(()), 0, 4, 18),
        ] {
            let h = Replay::default();
            let mut stats = Progress::default();
            let result = plan().run(&h, Frames(path.split_whitespace().collect()), &mut stats);
            assert_eq!(
                (result, stats.trees, stats.steps, h.frame.get()),
                (out, trees, steps, shots),
                "{path}"
            );
        }
    }
    #[test]
    #[ignore = "requires local Python TREE_ORACLE replay data"]
    fn replay_navigation() {
        let path = std::env::var_os("TREE_ORACLE").unwrap();
        let data = std::fs::read(std::path::Path::new(&path).with_file_name("nav.json")).unwrap();
        type Case = (String, u32, u32, bool, u32, u32, u32, Vec<Value>);
        let plan = plan();
        for (case, missing, vitality, ok, trees, steps, eaten, events) in
            serde_json::from_slice::<Vec<Case>>(&data).unwrap()
        {
            let h = Replay {
                missing,
                vitality,
                ..Default::default()
            };
            let mut stats = Progress::default();
            let result = plan.run(&h, Frames(case.split_whitespace().collect()), &mut stats);
            assert_eq!(
                h.events.into_inner(),
                events,
                "{case} missing={missing} vitality={vitality} {result:?}"
            );
            assert_eq!(
                (
                    matches!(result, Ok(()) | Err(Stop::Vitality)),
                    stats.trees,
                    stats.steps,
                    stats.eaten
                ),
                (ok, trees, steps, eaten),
                "{case} missing={missing} vitality={vitality} {result:?}"
            );
        }
    }
}
