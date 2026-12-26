use std::time::Duration;

use maa_framework::{context::Context, custom::ActionArgs};
use serde::Deserialize;

use super::{input, message};

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Forward,
    Backward,
    Left,
    Right,
    Wait,
    Off,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Seconds {
    Number(f64),
    Text(String),
}

impl Seconds {
    fn parse(self) -> Option<Duration> {
        let raw = match self {
            Self::Number(n) => n.to_string(),
            Self::Text(text) => text,
        };
        let raw = raw.trim();
        let (whole, fraction) = raw.split_once('.').unwrap_or((raw, "0"));
        if !(1..=2).contains(&whole.len())
            || !(1..=2).contains(&fraction.len())
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
            || (whole.len() > 1 && whole.starts_with('0'))
        {
            return None;
        }
        let seconds = raw.parse().ok()?;
        (0.01..=30.0)
            .contains(&seconds)
            .then(|| Duration::from_secs_f64(seconds))
    }
}

type Steps = Vec<(Direction, Seconds)>;

#[derive(Deserialize)]
#[serde(untagged)]
enum Route {
    Encoded(String),
    List(Steps),
}

#[derive(Deserialize)]
struct Params {
    #[serde(default = "empty")]
    movements: Route,
}

fn empty() -> Route {
    Route::List(Vec::new())
}

#[derive(Debug, PartialEq)]
pub(super) enum Step {
    Wait(Duration),
    Hold(u8, Duration),
}

pub(super) fn parse(param: &str) -> Result<Vec<Step>, String> {
    let params: Option<Params> = serde_json::from_str(if param.is_empty() { "{}" } else { param })
        .map_err(|e| format!("移动步骤格式无效。{e}"))?;
    let Some(params) = params else {
        return Ok(Vec::new());
    };
    let steps = match params.movements {
        Route::Encoded(text) => {
            serde_json::from_str(&text).map_err(|e| format!("移动步骤必须是 JSON 列表。{e}"))?
        }
        Route::List(steps) => steps,
    };
    let mut result = Vec::with_capacity(steps.len());
    for (i, (direction, seconds)) in steps.into_iter().enumerate() {
        if matches!(direction, Direction::Off) {
            continue;
        }
        let duration = seconds
            .parse()
            .ok_or_else(|| format!("第 {} 步时长应为 0.01 到 30 秒，最多两位小数。", i + 1))?;
        result.push(match direction {
            Direction::Forward => Step::Hold(b'W', duration),
            Direction::Backward => Step::Hold(b'S', duration),
            Direction::Left => Step::Hold(b'A', duration),
            Direction::Right => Step::Hold(b'D', duration),
            Direction::Wait => Step::Wait(duration),
            Direction::Off => unreachable!(),
        });
    }
    Ok(result)
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    let steps = match parse(args.param) {
        Ok(steps) => steps,
        Err(error) => {
            message::notify(context, args.node_name, &format!("自定义移动：{error}"));
            return false;
        }
    };
    let success = input::run(context, |session| {
        steps.iter().all(|step| match *step {
            Step::Wait(time) => session.wait(time),
            Step::Hold(key, time) => session.press(super::key::Binding::Key(key), time),
        })
    });
    let text = if !success {
        "自定义移动：移动失败或游戏不在前台，停止任务。"
    } else if steps.is_empty() {
        "自定义移动：未配置移动步骤，未执行任何操作。"
    } else {
        "自定义移动：已完成配置的移动操作。"
    };
    message::notify(context, args.node_name, text);
    success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_encoded_and_inline_routes() {
        let expected = [
            Step::Wait(Duration::from_millis(10)),
            Step::Hold(b'A', Duration::from_secs(30)),
        ];
        for param in [
            r#"{"movements":[["wait"," 0.01 "],["off",""],["left",30]]}"#,
            r#"{"movements":"[[\"wait\",0.01],[\"left\",\"30.00\"]]"}"#,
        ] {
            assert_eq!(parse(param).unwrap(), expected);
        }
        assert!(parse("{}").unwrap().is_empty());
    }

    #[test]
    fn validates_entire_route_before_any_input() {
        for tail in [
            r#"["back",1]"#,
            r#"["wait",0]"#,
            r#"["forward",30.01]"#,
            r#"["left","1.001"]"#,
            r#"["right","01"]"#,
            r#"["wait",true]"#,
        ] {
            assert!(parse(&format!(r#"{{"movements":[["forward",1],{tail}]}}"#)).is_err());
        }
    }
}
