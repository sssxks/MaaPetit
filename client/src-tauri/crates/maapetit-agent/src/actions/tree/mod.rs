mod blind;
mod swing;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    Stopped,
    NoTree,
    NoStamina,
    Blocked,
    Vitality,
    AxeLost,
    MissingFrame,
    NoStartLine,
    LineLost,
    NeedsCamera,
    Budget,
}
type Result<T = ()> = std::result::Result<T, Stop>;

#[derive(PartialEq, Debug, Clone, Copy)]
enum Prompt {
    Pick,
    Other,
    Pending,
}

trait Host {
    type Frame;
    fn now(&self) -> f64;
    fn check(&self) -> Result;
    fn wait(&self, s: f64) -> Result;
    fn hold(&self, key: &str, s: f64) -> Result;
    fn pressed<T>(&self, key: &str, body: impl FnOnce() -> Result<T>) -> Result<T>;
    fn turn(&self, dx: i32, dy: i32) -> Result;
    fn pitch(&self, u: f64) -> Result;
    fn capture(&self) -> Option<Self::Frame>;
    fn pixels<'a>(&self, _: &'a Self::Frame) -> Option<&'a [u8]> {
        None
    }
    fn patrol_frame(&self, _low: bool) -> Result<Option<Self::Frame>> {
        self.capture().map(Some).ok_or(Stop::MissingFrame)
    }
    fn log(&self, text: &str);
    fn count(&self, n: u32, unit: &str);
    fn axe(&self, f: &Self::Frame) -> bool;
    fn equip(&self, f: Option<&Self::Frame>) -> Result;
    fn walking(&self) -> Result;
    fn vitality(&self, f: &Self::Frame) -> bool;
    fn low(&self, f: &Self::Frame) -> bool;
    fn stamina(
        &self,
        f: Self::Frame,
        enabled: bool,
        attempt: Option<u32>,
    ) -> Result<(Self::Frame, u32)>;
    fn prompt(&self, f: &Self::Frame) -> Prompt;

    fn pickup_ready(&self) -> bool {
        true
    }
    fn pickup_walking(&self, f: &Self::Frame) -> Result {
        self.check()?;
        if self.pickup_ready() && self.prompt(f) == Prompt::Pick {
            self.check()?;
            self.hold("interact", 0.65)?;
            self.log("随手拾取：赶路时识别到「拾取」，已长按交互键。");
        }
        Ok(())
    }
}
mod axe;
mod pickup;
#[cfg(test)]
mod tests;

mod desktop;
mod food;
mod glyph;
mod guard;
pub(super) use food::Food as FoodVision;
pub(super) use guard::network_modal;
mod light;
mod line;
mod low;
mod mask;
mod model;
mod pitch;
mod ridge;
mod view;
mod yaw;

use low::Progress;
mod orchard;
mod side;
use super::{input, message};
use maa_framework::{context::Context, custom::ActionArgs};
use serde_json::Value;
use swing::{Chop, Swing};
fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())
}
fn pitch(p: &Value) -> f64 {
    let raw = &p["pitch_u"];
    let raw = if raw.is_null() || raw == "" {
        &p["pitch_up_dy"]
    } else {
        raw
    };
    let Some(n) = number(raw) else { return 0.55 };
    if !n.is_finite() || n <= 0. {
        return 0.;
    }
    (if n <= 1. {
        n
    } else if n <= 100. {
        n / 100.
    } else {
        n / 1680.
    })
    .clamp(0.05, 0.95)
}
fn option(p: &Value, key: &str) -> String {
    p[key]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}
fn settings(p: &Value) -> std::result::Result<line::Plan, &'static str> {
    let flag = |k: &str, default: bool| p.get(k).map_or(Some(default), Value::as_bool);
    let num = |k: &str, default: f64| number(&p[k]).filter(|n| n.is_finite()).unwrap_or(default);
    let pickup = flag("auto_pickup", true).ok_or("请核对自动拾取设置。")?;
    let on_move = flag("pickup_on_move", false).ok_or("请核对随手拾取设置。")? && pickup;
    let hold = if p["chop_hold_s"].is_null()
        || p["chop_hold_s"]
            .as_str()
            .is_some_and(|s| s.trim().is_empty())
    {
        0.
    } else {
        num("chop_hold_s", 3.5)
    };
    let swing = if hold > 0. {
        Swing::Held(hold.clamp(1., 15.))
    } else {
        Swing::Taps {
            hits: num("chop_hits", 3.).max(1.) as u32,
            interval: num("chop_interval_s", 1.7).clamp(0.5, 5.),
        }
    };
    let chop = Chop {
        face: "forward",
        facing: true,
        turn: None,
        swing,
        pickup: pickup.then(|| num("pickup_hold_s", 1.).max(0.20)),
        wait: 0.22,
        eat: flag("auto_eat", true).ok_or("请核对自动进食设置。")?,
    };
    Ok(line::Plan {
        chop,
        step: num("walk_step_s", 0.22).max(0.08),
        budget: num("max_steps_without_tree", 100.).max(10.) as u32,
        limit: num("max_trees", 0.) as u32,
        on_move,
        align: flag("align_camera", true).ok_or("请核对镜头设置。")?,
        ai: option(p, "line_detector") != "cv",
    })
}

fn execute(h: &desktop::Desktop<'_>, p: &Value) -> std::result::Result<bool, String> {
    let version = std::env::var("PI_MAAPETIT_APP_VERSION").unwrap_or_default();
    let version = version.trim().chars().take(32).collect::<String>();
    h.log(&format!(
        "自动砍树（版本 {}）。",
        if version.is_empty() {
            "未知"
        } else {
            &version
        }
    ));
    let style = option(p, "route_style");
    if style == "orchard_select" {
        return orchard::run(h, p).map_err(|e| format!("林区任务暂停，{e}"));
    }
    let mut stats = Progress::default();
    let result = if style == "blind" {
        blind::Layout::parse(p)
            .map_err(|e| format!("盲砍配置错误：{e}"))?
            .run(h)
    } else {
        let cfg = settings(p)?;
        match style.as_str() {
            "tiles" => line::Preset::parse(p)?.run(h, &cfg, &mut stats),
            "low_angle_backward" => low::Patrol {
                hold: match cfg.chop.swing {
                    Swing::Held(s) => s,
                    _ => 3.5,
                },
                pickup: cfg.chop.pickup,
                eat: cfg.chop.eat,
                on_move: cfg.on_move,
                step: cfg.step,
                limit: cfg.limit,
                budget: cfg.budget,
                pitch: pitch(p),
            }
            .desktop(h, &mut stats),
            "" | "line" => {
                let (light, valid) = light::Sun::parse(p);
                if option(p, "line_walk") == "side" {
                    side::run(
                        h,
                        &cfg,
                        light,
                        option(p, "tree_side") == "right",
                        &mut stats,
                    )
                } else {
                    if !valid {
                        h.log("游戏日照设置无效，按默认日出 07:00、日落 16:00 识别。");
                    }
                    cfg.desktop(h, light, &mut stats)
                }
            }
            _ => return Err(format!("未知的路线方案：{style}，请在自动砍树中重新选择。")),
        }
    };
    let reason = match result {
        Ok(()) => "任务完成",
        Err(Stop::NoStamina) => "体力不足且没有可吃的食物",
        Err(Stop::Vitality) => "联机生机值已耗尽",
        Err(Stop::NoStartLine) => "未在脚下确认路线起点",
        Err(Stop::LineLost) => "连续多步认不出脚下的路",
        Err(Stop::Budget) => "连续多步没有砍到树，请检查角色是否走偏或路线是否成环",
        Err(Stop::AxeLost) => "斧头被切走了",
        Err(Stop::Stopped) => "已停止或游戏失去焦点",
        Err(Stop::MissingFrame) => "无法获取游戏画面",
        Err(Stop::NeedsCamera) => "拐弯需要开启镜头调整",
        Err(Stop::NoTree) => "未找到树木",
        Err(Stop::Blocked) => "无法确认操作条件",
    };
    if style == "blind" {
        h.log(reason);
    } else {
        h.log(&format!(
            "自动砍树结束，{reason}。共完成 {} 处，走了 {} 步，进食 {} 次。",
            stats.trees, stats.steps, stats.eaten
        ));
    }
    Ok(matches!(
        result,
        Ok(()) | Err(Stop::NoStamina | Stop::Vitality)
    ))
}
pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    input::run(context, |session| {
        let report = |s: &str| {
            message::write("MaaPetit_TreeChopping", s);
            false
        };
        let Ok(p) = serde_json::from_str::<Value>(args.param) else {
            return report("请核对自动砍树配置。");
        };
        if !p.is_object() {
            return report("请核对自动砍树配置。");
        }
        let Some(h) = desktop::Desktop::new(session) else {
            return report("缺少砍树识别资源，请检查安装包。");
        };
        execute(&h, &p).unwrap_or_else(|s| report(&s))
    })
}
