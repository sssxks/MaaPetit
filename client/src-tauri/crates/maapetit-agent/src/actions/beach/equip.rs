use super::super::{
    claim::{Point, Screen},
    start_game::Step,
};
use super::{
    desktop::{Host, Key, Result},
    overlay,
    runtime::{Image, Run},
    tongs,
};
#[derive(PartialEq)]
enum Label {
    Tongs,
    Other,
    Unknown,
}
const CENTER: Point = (640, 360);
impl<H: Host> Run<H> {
    fn equipped(&self, f: &Image<H>) -> bool {
        self.tools.equipped(&self.cv, f.pixels(), || self.tab(f))
    }
    fn already_equipped(&mut self, f: &Image<H>) -> Result<bool> {
        if self.equipped(f) {
            return Ok(true);
        }
        if !self.tab(f) && overlay::cue(f.pixels()).is_some() {
            if let Step::Dismiss(pt) | Step::Pass(pt) = self.io.classify(f, 0) {
                self.io.point(pt, true)?;
                self.io.wait(0.8)?;
                let fresh = self.capture()?;
                return Ok(self.equipped(&fresh));
            }
        }
        Ok(false)
    }
    fn wheel(&self, f: &Image<H>) -> Result<(bool, Option<Point>)> {
        let badge = f.contains([1035, 40, 235, 110], &["工具焕新", "工具换新"])?;
        let (slot, visible) = self.tools.wheel(&self.cv, f.pixels());
        Ok((badge || visible, slot))
    }
    fn label(&self, f: &Image<H>, (x, y): Point) -> Result<Label> {
        let rois = [
            [(x - 90).max(0), (y - 95).max(0), 180, 90],
            [510, 290, 260, 140],
        ];
        for (label, keys) in [
            (Label::Tongs, &["赶海钳", "海钳", "赶海", "钳", "tongs"][..]),
            (
                Label::Other,
                &[
                    "钓竿", "鱼竿", "斧头", "斧子", "伐木", "水壶", "洒水", "浇水", "捕虫", "虫网",
                    "铲子", "相机",
                ][..],
            ),
        ] {
            for roi in rois {
                if f.read(roi)?.iter().any(|h| {
                    let s = h.text.to_ascii_lowercase();
                    keys.iter().any(|k| s.contains(k))
                }) {
                    return Ok(label);
                }
            }
        }
        Ok(Label::Unknown)
    }
    fn select(&mut self, p: Point) -> Result<bool> {
        let dx = p.0 - 640;
        let dy = ((p.1 - 360) as f64 / self.io.scale().max(0.5)).round_ties_even() as i32;
        for (gain, delay) in [(1., 0.15), (1.4, 0.12), (0., 0.14)] {
            if gain == 0. {
                self.io.point(p, false)?
            } else {
                let step = |v: i32| (v as f64 * gain).round_ties_even() as i32;
                self.io.turn(step(dx), step(dy))?;
            }
            self.io.wait(delay)?;
            let f = self.capture()?;
            let high = tongs::highlighted(f.pixels(), p);
            let label = self.label(&f, p)?;
            if high || label == Label::Tongs {
                return Ok(label != Label::Other);
            }
        }
        Ok(false)
    }
    fn open_wheel(&mut self, attempt: u32) -> Result<Option<Point>> {
        self.io.wait(0.28)?;
        let f = self.capture()?;
        let (mut open, mut slot) = self.wheel(&f)?;
        if !open {
            self.io.wait(0.22)?;
            let f = self.capture()?;
            (open, slot) = self.wheel(&f)?;
        }
        if !open {
            return Ok(None);
        }
        if let Some(p) = slot {
            self.select(p)?;
        } else {
            for (i, p) in [(810, 329), (469, 329), (496, 444)].into_iter().enumerate() {
                slot = Some(p);
                if i > 0 {
                    self.io.point(CENTER, false)?;
                    self.io.wait(0.06)?;
                }
                if self.select(p)? {
                    break;
                }
            }
        }
        if let (true, Some(p)) = (attempt >= 1, slot) {
            self.io.point(p, true)?;
            self.io.wait(0.12)?;
        }
        Ok(slot)
    }
    pub fn equip(&mut self) -> Result {
        if self.opts.patrol_only || !self.tools.ready() {
            return Ok(());
        }
        let f = self.frame(false)?;
        if overlay::map(&self.cv, f.pixels()) {
            return Err("地图遮挡游戏画面，已停止赶海。".into());
        }
        if self.already_equipped(&f)? {
            return Ok(());
        }
        for attempt in 0..3 {
            self.io.check()?;
            self.io.set(Key::Wheel, true)?;
            let result = self.open_wheel(attempt);
            self.io.set(Key::Wheel, false)?;
            let Some(slot) = result? else {
                if attempt < 2 {
                    self.io.wait(0.18)?;
                    let fresh = self.capture()?;
                    if self.already_equipped(&fresh)? {
                        return Ok(());
                    }
                }
                continue;
            };
            self.io.wait(0.42)?;
            let mut f = self.capture()?;
            if self.wheel(&f)?.0 {
                self.io.point(slot, true)?;
                self.io.wait(0.42)?;
                f = self.capture()?;
                if self.wheel(&f)?.0 {
                    self.tap(Key::Wheel, 0.)?;
                    self.io.wait(0.25)?;
                    f = self.capture()?;
                }
            }
            if !self.equipped(&f) && attempt < 2 {
                self.io.wait(0.22)?;
                f = self.capture()?;
            }
            if self.equipped(&f) {
                self.io
                    .log("检测到当前未手持赶海钳，已自动通过工具轮盘切换为赶海钳。");
                return Ok(());
            }
        }
        self.io
            .log("未能自动切换为赶海钳，请确认工具轮盘中已有赶海钳或手动切出赶海钳后重试。");
        Err("切换赶海钳失败".into())
    }
}
