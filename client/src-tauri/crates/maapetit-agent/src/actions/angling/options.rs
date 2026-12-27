//! Resolve only the active fishing node. Overrides of a sibling route must
//! never leak their limits, food preferences or recording policy into this run.
use super::super::{input::Session, key, recovery::Destination};
use super::{footprints::Plan, photo::Photos, progress::Limits};
use petit_task::CastTiming;
use serde::Deserialize;
use std::time::Duration;

const COAST: &str = "MaaPetit_CoastalFishing";
const LAKE: &str = "MaaPetit_InlandLakeFishing";
const BRIDGE: &str = "MaaPetit_BazaarBridgeFishing";
const PATROL: &str = "MaaPetit_CoastalPatrolTest";

pub(super) struct Options {
    pub timing: CastTiming,
    pub auto_eat: bool,
    pub fast_bite: bool,
    pub record: bool,
    pub photos: Option<Photos>,
    pub footprints: Option<Plan>,
    pub gold_only: bool,
    pub gold_priority: bool,
    pub sprint: bool,
    pub line_model: String,
    pub knock_silence: Option<Duration>,
    pub avoid_competition: bool,
    pub patrol_only: bool,
    pub direct_first_move: bool,
    pub limits: Limits,
    pub recovery: Option<Destination>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Quality {
    #[default]
    All,
    GoldOnly,
    GoldPriority,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Number {
    Integer(u32),
    Decimal(f64),
    Input(String),
}
impl Number {
    fn half_hour(self) -> bool {
        match self {
            Self::Integer(value) => value == 30,
            Self::Decimal(value) => value == 30.,
            Self::Input(text) => matches!(
                text.trim().to_ascii_lowercase().as_str(),
                "30" | "30m" | "half_hourly" | "half_hour"
            ),
        }
    }
    fn count(value: Option<Self>, default: u32) -> Result<u32, &'static str> {
        match value {
            None => Ok(default),
            Some(Self::Integer(n)) => Ok(n),
            Some(Self::Decimal(n)) => Ok(n as u32),
            Some(Self::Input(text)) if text.trim().is_empty() => Ok(default),
            Some(Self::Input(text)) => text
                .trim()
                .parse::<u32>()
                .map_err(|_| "钓鱼停止条件应为非负整数。"),
        }
    }
    fn seconds(
        value: Option<Self>,
        default: f64,
        min: f64,
        max: f64,
    ) -> Result<Duration, &'static str> {
        let n = match value {
            None => default,
            Some(Self::Integer(n)) => n.into(),
            Some(Self::Decimal(n)) => n,
            Some(Self::Input(text)) => text.trim().parse().map_err(|_| "钓鱼超时时间无效。")?,
        };
        if !n.is_finite() {
            return Err("钓鱼超时时间无效。");
        }
        Ok(Duration::from_secs_f64(n.clamp(min, max)))
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Parameters {
    fast_bite: bool,
    bite_timeout: Option<Number>,
    reel_timeout: Option<Number>,
    auto_eat: Option<bool>,
    auto_recover: bool,
    use_star_code: bool,
    star_code: Option<String>,
    record_harvest: Option<bool>,
    auto_radiant_screenshot: bool,
    auto_claim_footprints: bool,
    auto_claim_footprints_mode: Option<String>,
    auto_claim_footprints_time: Option<String>,
    auto_claim_footprints_interval_minutes: Option<Number>,
    radiant_screenshot_dir: Option<String>,
    radiant_screenshot_mask_uid: Option<bool>,
    target_quality: Quality,
    cast_strategy: Option<String>,
    always_sprint: bool,
    enable_sprint: Option<bool>,
    line_model: Option<String>,
    knock_sound_gate: bool,
    knock_silence_seconds: Option<Number>,
    avoid_competition: Option<bool>,
    patrol_only: bool,
    patrol_profile: Option<String>,
    max_catches: Option<Number>,
    custom_stop: bool,
    custom_target_catches: Option<Number>,
    custom_max_duration_minutes: Option<Number>,
    no_catch_stop_minutes: Option<Number>,
}

impl Options {
    pub(super) fn read(session: &Session<'_>, node: &str) -> Result<Self, &'static str> {
        let params = key::settings(session.context, node).ok_or("无法读取当前钓鱼任务设置。")?;
        Self::resolve(node, params)
    }
    fn resolve(node: &str, p: Parameters) -> Result<Self, &'static str> {
        let sprint = match node {
            COAST => p.always_sprint,
            LAKE => p.enable_sprint.unwrap_or(true),
            BRIDGE => false,
            PATROL => matches!(
                p.patrol_profile.as_deref().unwrap_or("contour_2d"),
                "current" | "contour_2d"
            ),
            _ => return Err("不支持的钓鱼任务入口。"),
        };
        let patrol_only = node == PATROL || p.patrol_only;
        let (target, minutes) = if patrol_only {
            (0, 0)
        } else if p.custom_stop && node != BRIDGE {
            let target = Number::count(p.custom_target_catches, 0)?;
            let minutes = Number::count(p.custom_max_duration_minutes, 0)?;
            if target == 0 && minutes == 0 {
                return Err("自定义停止条件至少需要一个有效的钓获条数或时长。");
            }
            (target, minutes)
        } else {
            (Number::count(p.max_catches, 0)?.min(500), 0)
        };
        let idle_minutes = if patrol_only || node == BRIDGE {
            0
        } else {
            Number::count(p.no_catch_stop_minutes, 5)?.min(999)
        };
        Ok(Self {
            timing: CastTiming {
                bite: Number::seconds(
                    p.bite_timeout,
                    if node == LAKE { 20. } else { 18. },
                    8.,
                    40.,
                )?,
                reel: Number::seconds(p.reel_timeout, 45., 15., 60.)?,
            },
            auto_eat: !patrol_only && p.auto_eat.unwrap_or(true),
            fast_bite: node == LAKE && !patrol_only && p.fast_bite,
            record: !patrol_only && p.record_harvest.unwrap_or(true),
            footprints: (!patrol_only && node != BRIDGE && p.auto_claim_footprints).then(|| {
                Plan::new(
                    p.auto_claim_footprints_mode.as_deref(),
                    p.auto_claim_footprints_time.as_deref(),
                    p.auto_claim_footprints_interval_minutes
                        .is_some_and(Number::half_hour),
                )
            }),
            photos: (!patrol_only && node != BRIDGE && p.auto_radiant_screenshot).then(|| {
                Photos::new(
                    p.radiant_screenshot_dir.as_deref(),
                    p.radiant_screenshot_mask_uid.unwrap_or(true),
                )
            }),
            gold_only: matches!(p.target_quality, Quality::GoldOnly),
            gold_priority: matches!(p.target_quality, Quality::GoldPriority),
            sprint,
            line_model: p.line_model.unwrap_or_else(|| "v7".into()),
            knock_silence: if node == LAKE && !patrol_only && p.knock_sound_gate {
                Some(
                    Number::seconds(p.knock_silence_seconds, 8., 4., 20.)
                        .unwrap_or(Duration::from_secs(8)),
                )
            } else {
                None
            },
            avoid_competition: node == BRIDGE && p.avoid_competition.unwrap_or(true),
            patrol_only,
            direct_first_move: !patrol_only
                && node != BRIDGE
                && !matches!(
                    p.cast_strategy.as_deref().map(str::trim),
                    Some("center_recheck")
                ),
            limits: Limits {
                target,
                minutes,
                idle_minutes,
            },
            recovery: if node == COAST && !patrol_only && p.auto_recover {
                Some(Destination::parse(p.use_star_code, p.star_code.as_deref())?)
            } else {
                None
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::progress::{Decision, Goal, Problem};
    use super::*;
    use serde_json::{json, Value};
    use std::time::Instant;
    fn resolve(node: &str, params: Value) -> Result<Options, &'static str> {
        Options::resolve(node, serde_json::from_value(params).unwrap())
    }
    #[test]
    fn opt_out_disables_audio_and_only_the_lake_reads_its_threshold() {
        for (value, seconds) in [
            (json!("4"), 4),
            (json!(3), 4),
            (json!(25), 20),
            (json!(""), 8),
        ] {
            let opts = json!({"knock_sound_gate":true,"knock_silence_seconds":value});
            assert_eq!(
                resolve(LAKE, opts.clone()).unwrap().knock_silence,
                Some(Duration::from_secs(seconds))
            );
            for node in [BRIDGE, COAST, PATROL] {
                assert_eq!(resolve(node, opts.clone()).unwrap().knock_silence, None);
            }
        }
        assert_eq!(
            resolve(LAKE, json!({"knock_sound_gate":false}))
                .unwrap()
                .knock_silence,
            None
        );
    }
    #[test]
    fn shipped_routes_follow_their_own_defaults() {
        let pipeline: Value = serde_json::from_str(include_str!(
            "../../../../../../../resource/pipeline/common.json"
        ))
        .unwrap();
        for (node, secs, sprint) in [
            (COAST, 18, false),
            (LAKE, 20, true),
            (BRIDGE, 18, false),
            (PATROL, 18, true),
        ] {
            let p = resolve(node, pipeline[node]["custom_action_param"].clone()).unwrap();
            assert_eq!(p.timing.bite, Duration::from_secs(secs));
            assert_eq!(p.timing.reel, Duration::from_secs(45));
            assert_eq!(p.sprint, sprint);
            assert!(!p.fast_bite);
            let requested = resolve(node, json!({"fast_bite":true})).unwrap();
            assert_eq!(requested.fast_bite, node == LAKE);
            assert_eq!(
                p.knock_silence,
                (node == LAKE).then_some(Duration::from_secs(8))
            );
            assert_eq!(p.line_model, "v7");
            assert_eq!(p.avoid_competition, node == BRIDGE);
            assert_eq!(p.patrol_only, node == PATROL);
            assert!(p.recovery.is_none());
            assert_eq!(p.direct_first_move, matches!(node, COAST | LAKE));
            assert_eq!(p.auto_eat, node != PATROL);
            assert_eq!(p.record, node != PATROL);
            assert_eq!(p.limits.idle_minutes == 5, matches!(node, LAKE | COAST));
        }
    }
    #[test]
    fn visits_use_only_an_explicit_coastal_destination() {
        let mut param = json!({"auto_recover":true,"use_star_code":true,"star_code":"bad"});
        assert!(resolve(COAST, param.clone()).is_err());
        for node in [BRIDGE, LAKE, PATROL] {
            assert!(resolve(node, param.clone()).unwrap().recovery.is_none());
        }
        param["star_code"] = json!("aSIa-AbcD1234");
        assert!(resolve(COAST, param.clone())
            .unwrap()
            .recovery
            .unwrap()
            .code
            .is_some());
        param["use_star_code"] = json!(false);
        assert!(resolve(COAST, param.clone())
            .unwrap()
            .recovery
            .unwrap()
            .code
            .is_none());
        param["patrol_only"] = json!(true);
        assert!(resolve(COAST, param).unwrap().recovery.is_none());
    }

    #[test]
    fn completed_goals_win_even_when_the_idle_deadline_came_first() {
        let p = resolve(
            COAST,
            json!({
                "max_catches":20, "custom_stop":true, "custom_target_catches":"700",
                "custom_max_duration_minutes":10, "no_catch_stop_minutes":"5"
            }),
        )
        .unwrap();
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut progress = p.limits.start(start, false);
        progress.caught(at(299));
        assert_eq!(progress.check(at(598), 699, false), Decision::Continue);
        assert_eq!(
            progress.check(at(599), 699, false),
            Decision::Stop(Problem::Idle(5))
        );
        assert_eq!(
            progress.check(at(620), 699, false),
            Decision::Finish(Goal::Time(10))
        );
        assert_eq!(
            progress.check(at(620), 700, false),
            Decision::Finish(Goal::Catches(700))
        );
        assert!(resolve(
            LAKE,
            json!({"custom_stop":true,"custom_max_duration_minutes":"","max_catches":100})
        )
        .is_err());
        let only_time=resolve(LAKE,json!({"custom_stop":true,"custom_target_catches":"","custom_max_duration_minutes":"10","no_catch_stop_minutes":0})).unwrap();
        assert_eq!(
            only_time
                .limits
                .start(start, false)
                .check(at(599), 900, false),
            Decision::Continue
        );
    }
    #[test]
    fn legacy_clamps_and_patrol_guards() {
        let params = json!({"max_catches":600,"bite_timeout":3.5,"reel_timeout":"120","target_quality":"gold_only","always_sprint":true,"record_harvest":false});
        let p = resolve(COAST, params.clone()).unwrap();
        assert_eq!(p.timing.bite, Duration::from_secs(8));
        assert_eq!(p.timing.reel, Duration::from_secs(60));
        assert!(p.gold_only && !p.gold_priority && p.sprint && !p.record);
        let start = Instant::now();
        assert_eq!(
            p.limits.start(start, false).goal(start, 500),
            Some(Goal::Catches(500))
        );
        let p = resolve(PATROL, params).unwrap();
        assert!(p.patrol_only && !p.auto_eat && !p.record);
        assert_eq!(
            p.limits
                .start(start, false)
                .check(start + Duration::from_secs(86400), u32::MAX, false),
            Decision::Continue
        );
        assert!(
            resolve(LAKE, json!({"target_quality":"gold_priority"}))
                .unwrap()
                .gold_priority
        );
        assert!(resolve(COAST, json!({"reel_timeout":"NaN"})).is_err());
    }
}
