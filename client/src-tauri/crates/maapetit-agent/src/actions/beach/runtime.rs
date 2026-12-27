use super::super::{
    assist::{self, DialogueDetector},
    claim::Screen,
    cv::Cv,
    tree::FoodVision,
};
use super::{
    desktop::{Host, Key, Network, Result},
    model::Model,
    motion::Walk,
    options::{Direction, Options},
    reward::Results,
    terrain::Terrain,
    tongs::{Prompt, Tools},
    Detection,
};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path, rc::Rc};
pub(super) type Image<H> = Rc<<H as Host>::Image>;
pub(super) type Sight<H> = (Detection, Image<H>);
#[derive(Default)]
pub(super) struct Counters {
    pub frames: u32,
    pub acquired: u32,
    pub rechases: u32,
    pub matched: u32,
    pub missed: u32,
    pub retries: u32,
    pub suppressed: u32,
    pub losses: u32,
    pub next_loss: f64,
}
pub(super) struct Run<H: Host> {
    pub io: H,
    pub opts: Options,
    pub cv: Cv,
    pub detector: std::sync::Arc<std::sync::Mutex<Model>>,
    pub segmenter: Model,
    pub coast: Option<Model>,
    pub terrain: Terrain,
    pub sand: super::lane::Return,
    pub orbit: super::orbit::Orbit,
    pub dialogue: DialogueDetector,
    pub food: FoodVision,
    pub tools: Tools,
    pub tackle: Option<assist::fishing::Tackle>,
    pub icon: Option<Prompt>,
    pub count: Counters,
    pub results: Results,
    pub baseline: Option<Image<H>>,
    pub last: Option<Image<H>>,
    pub evidence: Option<super::recording::Evidence>,
    pub network: Network,
    pub reconnects: Vec<f64>,
    pub next_popup: f64,
    pub popup: Option<super::overlay::Cue>,
    pub toast: Option<image::GrayImage>,
    pub rejected: Option<image::GrayImage>,
    pub bag: Option<super::meal::Bag>,
    pub next_status: f64,
    pub grace: f64,
    pub recoveries: u32,
    pub next_record: f64,
    pub account_checked: bool,
    pub next_crop: f64,
    pub walk: Walk,
    pub held: bool,
    pub forward_since: Option<f64>,
    pub sprint_at: f64,
    pub sprint_frame: Option<Image<H>>,
    pub dir: Option<Direction>,
    pub yaw: f64,
    pub path: super::path::Path,
    pub heading: super::path::Heading,
    pub pitch: i32,
    pub overhead: bool,
    pub cooldown: f64,
    pub prompt_used: bool,
    pub retry_at: f64,
    pub pursuit: Option<u32>,
    pub target: Option<Detection>,
    pub post_sweep: bool,
    pub sibling: f64,
    pub running_exit: bool,
    pub empty_hint: Option<Detection>,
    pub hint_after: f64,
    pub details: HashMap<String, u8>,
    pub detail_window: f64,
}
impl<H: Host> Run<H> {
    pub fn load(io: H, opts: Options, network: Network, root: &Path) -> Result<Self> {
        let cv = Cv::load().ok_or("无法加载赶海图像识别组件。")?;
        let model = root.join("model");
        let images = root.join("image");
        let detector = Model::load(&model.join("beachcombing/beachcombing_det.onnx"), 0)
            .ok_or("赶海目标检测模型（beachcombing_det.onnx）不可用，请检查模型文件。")?;
        let segmenter = Model::load(&model.join("beachcombing/beach_seg.onnx"), 0)
            .ok_or("赶海地形分割模型（beach_seg.onnx）不可用，请检查模型文件。")?;
        let coast = Model::load(&model.join("coastal/coastal_seg.onnx"), 0);
        let dialogue = DialogueDetector::load(&images).ok_or("无法读取对话模板。")?;
        let food =
            FoodVision::load(&images.join("exploration")).ok_or("无法读取食物快捷栏模板。")?;
        let tools = Tools::load(&cv, &images);
        let icon = Prompt::load(&cv, &images);
        if !opts.patrol_only && icon.is_none() {
            return Err("缺少黄色赶海钳提示模板".into());
        }
        Ok(Self {
            io,
            dir: opts.dir,
            opts,
            bag: super::meal::Bag::load(&cv, &images.join("exploration")),
            rejected: image::open(images.join("exploration/food_ui_blocked.png"))
                .ok()
                .map(|v| v.into_luma8()),
            cv,
            detector: std::sync::Arc::new(std::sync::Mutex::new(detector)),
            segmenter,
            coast,
            dialogue,
            food,
            tools,
            tackle: assist::fishing::Tackle::load(super::super::viewport::REFERENCE),
            icon,
            terrain: Terrain::default(),
            sand: Default::default(),
            orbit: Default::default(),
            results: Results::default(),
            count: Counters::default(),
            baseline: None,
            last: None,
            evidence: None,
            network,
            reconnects: vec![],
            next_popup: 0.,
            popup: None,
            toast: image::open(images.join("exploration/food_no_stamina.png"))
                .ok()
                .map(|v| v.into_luma8()),
            next_status: 0.,
            grace: 0.,
            recoveries: 0,
            next_record: 0.,
            account_checked: false,
            next_crop: 0.,
            walk: Walk::STOP,
            held: false,
            forward_since: None,
            sprint_at: -999.,
            sprint_frame: None,
            yaw: 0.,
            path: Default::default(),
            heading: Default::default(),
            pitch: 0,
            overhead: false,
            cooldown: 0.,
            prompt_used: false,
            retry_at: f64::INFINITY,
            pursuit: None,
            target: None,
            post_sweep: false,
            sibling: 0.,
            running_exit: false,
            empty_hint: None,
            hint_after: 0.,
            details: HashMap::new(),
            detail_window: 0.,
        })
    }
    pub fn now(&self) -> f64 {
        self.io.now()
    }
    pub fn done(&self) -> bool {
        self.results.catches >= self.opts.limit
    }
    pub fn feet(&self) -> f64 {
        360. + self.io.scale()
            * if self.overhead {
                60.
            } else {
                180. - self.pitch as f64 * 0.06
            }
    }
    pub fn metadata(&self) -> Value {
        json!({"target_mode":"all","patrol_direction":self.dir.map(Direction::name).unwrap_or("auto"),
        "max_catches":self.opts.limit,"confidence_percent":(100.*self.opts.confidence).round_ties_even()as i32,
        "rechase_confidence_percent":(100.*self.opts.rechase).round_ties_even()as i32,
        "attempts":self.results.attempts,"unconfirmed":self.results.unconfirmed})
    }
    pub fn release(&mut self) {
        self.io.release();
        self.held = false;
        self.walk = Walk::STOP;
        self.forward_since = None;
    }
    pub fn walk(&mut self, to: Walk) -> Result {
        use Key::*;
        let keys = |v: Walk| [v.forward > 0, v.forward < 0, v.side < 0, v.side > 0];
        let (before, after) = (keys(self.walk), keys(to));
        for down in [false, true] {
            for (i, k) in [Forward, Back, Left, Right].into_iter().enumerate() {
                if before[i] != after[i] && after[i] == down {
                    self.io.check()?;
                    self.io.set(k, down)?;
                    self.io.check()?;
                }
            }
        }
        if to.forward > 0 && self.walk.forward <= 0 {
            self.forward_since = Some(self.now())
        } else if to.forward <= 0 {
            self.forward_since = None
        }
        self.walk = to;
        Ok(())
    }
    pub fn stop(&mut self) -> Result {
        self.walk(Walk::STOP)
    }
    pub fn turn(&mut self, dx: i32, dy: i32, scale: f64) -> Result {
        self.io.check()?;
        let dx = dx.clamp(-8192, 8192);
        self.io.turn(dx, dy.clamp(-280, 280))?;
        self.yaw += dx as f64 / scale;
        self.path.turn(dx as f64 / scale);
        self.io.check()
    }
    pub fn camera(&mut self, dx: i32, dy: i32) -> Result {
        self.turn(dx, dy, 8.)
    }
    pub fn tap(&mut self, k: Key, s: f64) -> Result {
        if !self.io.tap(k, s)? {
            self.io.check()?;
            return Err("赶海按键失败。".into());
        }
        Ok(())
    }
    pub fn sprint(&mut self, f: &Image<H>, mode: &str) -> Result {
        let now = self.now();
        if now - self.sprint_at >= 0.45
            && !self
                .sprint_frame
                .as_ref()
                .is_some_and(|old| Rc::ptr_eq(f, old))
            && assist::glow(f.pixels(), self.io.scale())
        {
            self.tap(Key::Sprint, 0.03)?;
            self.sprint_at = now;
            self.sprint_frame = Some(f.clone());
            self.trace(&format!("赶海自动关闭疾跑[{mode}]。"));
        }
        Ok(())
    }
    pub fn sneak(&mut self, f: &Image<H>) -> Result {
        self.stop()?;
        if !self.held {
            self.sprint(f, "sneak")?;
            self.io.set(Key::Primary, true)?;
            self.held = true;
            self.io.check()?;
            self.trace("发现虾类目标，已停步并按住赶海钳左键潜行。");
        }
        Ok(())
    }
    pub fn prompt(&mut self, f: &Image<H>, fast: bool) -> bool {
        let hit = self
            .icon
            .as_ref()
            .is_some_and(|p| p.detect(f.pixels(), fast, false).is_some());
        if !hit || self.now() >= self.retry_at {
            self.prompt_used = false;
        }
        hit && !self.prompt_used
    }
    pub fn detail(&mut self, text: &str) {
        if self.now() >= self.detail_window {
            self.details.clear();
            self.detail_window = self.now() + 60.;
        }
        let n = self.details.get(text).copied().unwrap_or_default();
        if n >= 2 || (n == 0 && self.details.len() >= 20) {
            self.count.suppressed += 1;
            return;
        }
        self.details.insert(text.into(), n + 1);
        self.io.log(text);
    }
    pub fn trace(&mut self, text: &str) {
        if self.opts.debug {
            self.detail(text)
        }
    }
}
