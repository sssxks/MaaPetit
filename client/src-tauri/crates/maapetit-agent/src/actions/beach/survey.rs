use super::super::{claim::Screen, cv::LINEAR};
use super::{
    associate::crop,
    desktop::{Host, Result},
    detect::Scan,
    motion::Walk,
    runtime::{Image, Run},
    tracking::{dist, priority, project},
    Detection,
};
pub(super) const BLOCKED: &str = "检测到地图、对话或弹窗遮挡，已停止赶海。";
pub(super) struct Sighting<H: Host> {
    pub target: Detection,
    pub frame: Image<H>,
    pub level: bool,
}
pub(super) struct Watch<H: Host> {
    pub sight: Option<Sighting<H>>,
    pub blocked: bool,
    pub boxes: Vec<Detection>,
}
const SCALE: f64 = 15.;
impl<H: Host> Run<H> {
    pub fn sea(&self) -> i8 {
        self.dir.map_or(0, |d| d.sea())
    }
    pub fn feet_row(&self, f: &Image<H>) -> Option<i32> {
        let top = (360. - 40. * self.io.scale()).round_ties_even() as i32;
        let bottom = (360. + 220. * self.io.scale()).round_ties_even() as i32;
        let patch = crop(f.pixels(), 580, top, 120, bottom - top);
        let gray = self
            .cv
            .gray(&self.cv.resize(&patch, 120, 3, (120, 260), LINEAR), 120);
        let edges = self.cv.edges(&gray, 120)?;
        let detail: [usize; 26] = std::array::from_fn(|i| {
            edges[i * 1200..][..1200]
                .iter()
                .filter(|&&p| p != 0)
                .count()
        });
        if detail[..12].iter().filter(|&&n| n >= 80).count() < 9 {
            return None;
        }
        (13..24)
            .find(|&i| detail[i - 1] >= 60 && detail[i..i + 3].iter().all(|&n| n < 60))
            .map(|i| 320 + 10 * i as i32)
    }
    fn invalidate(&mut self) {
        self.terrain.ocean = None;
        self.terrain.ground = None;
        self.terrain.reefs.clear()
    }
    pub fn orient(&mut self, dx: i32) -> Result {
        self.turn(dx, 0, SCALE)
    }
    pub fn view(&mut self, dx: i32, down: bool, initial: bool) -> Result {
        self.stop()?;
        let steps = if !down {
            4
        } else if initial {
            11
        } else {
            5
        };
        let at = |i: i32| ((dx * i) as f64 / steps as f64).round_ties_even() as i32;
        for i in 0..steps {
            self.turn(at(i + 1) - at(i), if down { 260 } else { -250 }, SCALE)?;
            self.io.wait(0.025)?;
        }
        self.io.wait(if down { 0.075 } else { 0.16 })?;
        self.invalidate();
        Ok(())
    }
    pub fn route_frame(&mut self) -> Result<Image<H>> {
        let f = self.frame(false)?;
        if !self.blocked(&f)? {
            return Ok(f);
        }
        self.stop()?;
        if self.opts.continuous {
            self.io.wait(0.18)?;
            let f = self.frame(false)?;
            if self.idle(&f)? {
                return Ok(f);
            }
        }
        Err(BLOCKED.into())
    }
    pub fn watch(
        &mut self,
        f: &Image<H>,
        pier: &[u8],
        level: bool,
        reefs: bool,
    ) -> Result<Watch<H>> {
        let boxes = if self.opts.patrol_only && !reefs {
            vec![]
        } else {
            self.survey_boxes(
                f,
                self.opts.confidence.min(0.45),
                None,
                !(level && self.opts.continuous),
            )?
        };
        self.io.check()?;
        let blocked = reefs
            && boxes.iter().any(|d| {
                let [l, t, r, b] = d.rect;
                d.id == 14 && d.score >= 0.45 && l < 745. && r > 535. && b > 175. && t < 450.
            });
        let now = self.now();
        let mut watch = Watch {
            sight: None,
            blocked,
            boxes,
        };
        if self.opts.patrol_only || now < self.cooldown {
            return Ok(watch);
        }
        if !level {
            self.terrain.ground = None
        }
        let ignore = self.empty_hint.filter(|_| now < self.hint_after);
        let hits = self.filter(f, &watch.boxes, true, false);
        if let Some(target) = priority(hits.into_iter().filter(|d| {
            (level || dist(d.center(), (640., 420.)) >= 55.)
                && self.clear_of_pier(*d, Some(pier), level)
                && !ignore
                    .is_some_and(|old| old.id == d.id && dist(d.center(), old.center()) <= 120.)
        })) {
            self.stop()?;
            watch.sight = Some(Sighting {
                target,
                frame: f.clone(),
                level,
            });
        }
        Ok(watch)
    }
    fn sample(&mut self, f: Image<H>, yaw: Option<f64>) -> Result<bool> {
        if self.walk != Walk::STOP
            && (self.snow(&f, self.feet()) || !self.lane(&f, self.walk, false)?)
        {
            self.stop()?
        }
        let focus = yaw
            .map(|angle| (640. + project(-angle, 0, 1.).0, 300.))
            .filter(|p| (0.0..=1280.).contains(&p.0));
        let hits = self.detect(
            &f,
            Scan {
                survey: true,
                focus,
                ..Default::default()
            },
        )?;
        let Some(t) = priority(hits.into_iter().filter(|d| {
            yaw.is_none()
                || d.species() == 7
                || d.species() == 5 && focus.is_some_and(|p| (d.center().0 - p.0).abs() <= 150.)
        })) else {
            return Ok(false);
        };
        self.stop()?;
        self.pursue(t, f, None, false, true, false)?;
        Ok(true)
    }
    pub fn sweep(
        &mut self,
        dx: i32,
        seconds: f64,
        follow: bool,
        start: Option<f64>,
    ) -> Result<bool> {
        self.stop()?;
        let mut approach = dx;
        let mut steps = ((dx.abs() + 89) / 90).max(1);
        if start.is_some() {
            steps = 4
        } else if self.opts.continuous {
            if seconds < 1. || follow {
                if dx.abs() > 180 {
                    approach -= dx.signum() * 90;
                    steps = (approach.abs() + 449) / 450
                }
            } else if dx.abs() == 5400 {
                steps = 8
            } else if dx.abs() == 1350 {
                steps = 4
            }
        }
        let n = steps + i32::from(approach != dx);
        let t = start.unwrap_or_else(|| self.now());
        let mut sent = 0;
        for i in 1..=n {
            let end = if i > steps {
                dx
            } else {
                ((approach * i) as f64 / steps as f64).round_ties_even() as i32
            };
            if end != sent {
                self.orient(end - sent)?;
                sent = end
            }
            self.invalidate();
            let index = if start.is_some() { i } else { i - 1 };
            let due =
                t + index as f64 * seconds / n as f64 + if start.is_none() { 0.05 } else { 0. };
            self.io.wait((due - self.now()).max(0.05))?;
            let f = self.route_frame()?;
            if self.sample(f, follow.then_some((dx - sent) as f64 / SCALE))? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn survey(&mut self, side: i8, hint: Option<Detection>) -> Result<bool> {
        self.stop()?;
        let angle = hint.map_or(-90. * side as f64, |d| {
            let (x, y) = d.center();
            (x - 640.).atan2(420. - y).to_degrees().clamp(-105., 105.)
        });
        let dx = (angle * SCALE).round_ties_even() as i32;
        self.view(0, false, false)?;
        let mut f = self.route_frame()?;
        if self.feet_row(&f).is_some_and(|y| y < 525) {
            self.camera(0, -180)?;
            self.io.wait(0.16)?;
            f = self.route_frame()?
        }
        let follow = hint.is_some_and(|d| d.species() == 5);
        let start = self.now();
        if self.sample(f, follow.then_some(angle))?
            || if hint.is_none() {
                self.sweep(dx, 1., false, Some(start))?
            } else {
                dx != 0 && self.sweep(dx, 0.24, follow, None)?
            }
        {
            return Ok(true);
        }
        self.view(-dx, true, false)?;
        Ok(false)
    }
    pub fn after_harvest(&mut self, side: i8, mut before: u32) -> Result {
        while before < self.results.catches && !self.done() {
            before = self.results.catches;
            self.stop()?;
            if !self.sweep(-5400 * side as i32, 1.6, false, None)? {
                break;
            }
        }
        Ok(())
    }
}
