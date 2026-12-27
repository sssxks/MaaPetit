use super::super::claim::Screen;
use super::{
    desktop::{Host, Result},
    horizon,
    motion::Walk,
    reef::Leg,
    runtime::{Image, Run},
    shore::{count, ratio, surf},
};
const CORRIDOR: [usize; 4] = [540, 230, 740, 410];
pub(super) const BAND: [usize; 4] = [0, 110, 1280, 600];
fn gap(w: &[u8]) -> bool {
    ratio(w, [154, 0, 1126, 216]) >= 0.08 && ratio(w, CORRIDOR) <= 0.05
}
#[derive(Clone, Copy, PartialEq)]
enum Lane {
    Blocked,
    Frontal,
    Edge,
    Clear,
}
impl<H: Host> Run<H> {
    pub fn route_masks(&mut self, f: &Image<H>) -> Result<Vec<u8>> {
        self.coastal(f)?
            .ok_or("赶海寻岸需要海岸分割模型，请检查 coastal_seg.onnx。".into())
    }
    pub fn deep_sea(&self) -> &[u8] {
        self.terrain
            .ocean
            .as_deref()
            .expect("route_masks succeeded")
    }
    pub fn water(&self, f: &Image<H>, pier: &[u8]) -> Result<Vec<u8>> {
        surf(&self.cv, f.pixels(), self.deep_sea(), pier).ok_or("无法分割岸边浪花。".into())
    }
    pub fn probe_outer(&mut self, water: &[u8], mut pier: Vec<u8>) -> Result<Leg<H>> {
        if !gap(water) {
            return Ok(Leg::Blocked);
        }
        let until = self.now() + 2.2;
        let result = (|| {
            let mut result = Leg::Blocked;
            while self.now() < until {
                if count(&pier, [530, 160, 750, 460]) > 0 {
                    break;
                }
                self.walk(Walk::FORWARD)?;
                result = Leg::Clear;
                self.io.wait(0.10)?;
                let f = self.route_frame()?;
                if self.snow(&f, 420.) {
                    break;
                }
                pier = self.route_masks(&f)?;
                let watch = self.watch(&f, &pier, false, true)?;
                if let Some(t) = watch.sight {
                    return Ok(Leg::Target(t));
                }
                if watch.blocked {
                    break;
                }
                let water = self.water(&f, &pier)?;
                if ratio(&water, BAND) >= 0.03 || !gap(&water) {
                    break;
                }
            }
            Ok(result)
        })();
        self.stop()?;
        result
    }
    pub fn find_outer(&mut self) -> Result<Leg<H>> {
        self.view(0, false, false)?;
        let retries = self.count.retries;
        if retries > 0 {
            self.camera(0, [-180, 160, 0][(retries as usize - 1) % 3])?;
            self.io.wait(0.16)?;
        }
        let stride = if !self.opts.continuous {
            6
        } else if retries > 0 {
            18
        } else {
            30
        };
        let mut swept = 0;
        loop {
            let mut dry = true;
            let mut step = stride;
            for sample in 0..2 {
                if sample > 0 {
                    self.io.wait(0.06)?
                }
                let f = self.route_frame()?;
                let pier = self.route_masks(&f)?;
                self.segment(&f)?;
                let watch = self.watch(&f, &pier, true, true)?;
                if let Some(t) = watch.sight {
                    return Ok(Leg::Target(t));
                }
                step = if self.opts.continuous && count(&pier, [100, 45, 1180, 465]) > 0 {
                    9
                } else {
                    stride
                };
                if watch.blocked {
                    break;
                }
                let view = horizon::View {
                    cv: &self.cv,
                    frame: f.pixels(),
                    ocean: self.deep_sea(),
                    pier: &pier,
                    ground: self.terrain.ground.as_deref().unwrap(),
                };
                if !(view.level()
                    || self.opts.continuous
                        && (view.from_sand()
                            || view.exit(self.sea())
                            || retries > 0 && (view.distant() || view.sunset())))
                {
                    break;
                }
                dry &= horizon::sand(view.ground);
                if sample == 1 {
                    self.view(0, true, false)?;
                    return Ok(if dry { Leg::Sand } else { Leg::Clear });
                }
            }
            swept += step;
            if swept >= 360 {
                break;
            }
            self.orient(step * if self.sea() < 0 { -15 } else { 15 })?;
            self.io.wait(0.05)?;
        }
        self.view(0, true, false)?;
        Ok(Leg::Blocked)
    }
    pub fn approach_outer(&mut self, dry: bool) -> Result<Leg<H>> {
        let deadline = self.now() + 3.5;
        let mut reference: Option<Image<H>> = None;
        let mut moved = self.now();
        let mut advanced = false;
        let mut previous = None;
        let mut turn = 0;
        let mut outcome = "贴近外沿时中断";
        let result = (|| {
            loop {
                if self.now() >= deadline {
                    outcome = "贴近外沿超时";
                    break;
                }
                let f = self.route_frame()?;
                if self.snow(&f, 420.) {
                    outcome = "前方雪地";
                    return Ok(Leg::Blocked);
                }
                let pier = self.route_masks(&f)?;
                let water = self.water(&f, &pier)?;
                let watch = self.watch(&f, &pier, false, true)?;
                if let Some(t) = watch.sight {
                    outcome = "发现目标，转入追捕";
                    return Ok(Leg::Target(t));
                }
                let corridor = ratio(&water, CORRIDOR);
                let deck = count(&pier, [520, 150, 760, 460]) > 0;
                let lane = if deck || watch.blocked {
                    Lane::Blocked
                } else if self.dir.is_some() && corridor > 0.15 {
                    Lane::Frontal
                } else if corridor > 0.05 || ratio(&water, BAND) >= 0.03 {
                    Lane::Edge
                } else {
                    self.segment(&f)?;
                    if horizon::safe(self.terrain.ground.as_deref().unwrap(), dry) {
                        Lane::Clear
                    } else {
                        Lane::Blocked
                    }
                };
                if previous != Some(lane) {
                    self.stop()?;
                    previous = Some(lane);
                    reference = None;
                    self.io.wait(0.06)?;
                    continue;
                }
                if turn != 0 {
                    outcome = "已调整沿岸方向";
                    if lane == Lane::Clear {
                        self.orient((-0.5 * turn as f64).round_ties_even() as i32)?;
                        self.io.wait(0.11)?
                    }
                    break;
                }
                if lane == Lane::Frontal {
                    turn = -675 * self.sea() as i32;
                    self.orient(turn)?;
                    self.io.wait(0.11)?;
                    previous = None;
                    continue;
                }
                if lane != Lane::Clear {
                    outcome = if lane == Lane::Edge {
                        "已见外沿"
                    } else if watch.blocked {
                        "前方礁石"
                    } else if deck {
                        "前方码头"
                    } else {
                        "前方通道不安全"
                    };
                    break;
                }
                let now = self.now();
                if reference.as_ref().is_none_or(|prev| {
                    super::progress::motion(&self.cv, prev.pixels(), f.pixels(), 0, &water) >= 2.
                }) {
                    advanced |= reference.is_some();
                    reference = Some(f);
                    moved = now
                } else if now - moved >= 0.8 {
                    outcome = "连续 0.8 秒未检测到位移";
                    return Ok(Leg::Blocked);
                }
                if now >= deadline {
                    outcome = "贴近外沿超时";
                    break;
                }
                self.walk(Walk::FORWARD)?;
                self.io.wait(0.10)?;
            }
            Ok(if advanced { Leg::Clear } else { Leg::Blocked })
        })();
        self.stop()?;
        self.detail(&format!(
            "赶海寻岸，{outcome}，本段{}有效位移。",
            if advanced { "有" } else { "无" }
        ));
        result
    }
}
