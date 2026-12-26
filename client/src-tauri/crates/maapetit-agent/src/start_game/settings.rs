use super::Number;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Default)]
struct Config {
    #[serde(rename = "globalOptionValues", default)]
    global: Options,
}

#[derive(Deserialize, Default)]
struct Options {
    #[serde(rename = "NetworkReconnect")]
    reconnect: Option<Switch>,
    #[serde(rename = "NetworkReconnectLimits")]
    limits: Option<Limits>,
}

#[derive(Deserialize)]
struct Switch {
    value: Option<bool>,
    #[serde(rename = "caseName")]
    case_name: Option<String>,
}

#[derive(Deserialize)]
struct Limits {
    values: Values,
}
#[derive(Deserialize, Default)]
struct Values {
    max_retries: Option<Number>,
    max_wait_seconds: Option<Number>,
}

#[derive(Serialize)]
pub(super) struct Reconnect {
    enabled: bool,
    max_retries: u64,
    max_wait_seconds: u64,
}

pub(super) fn reconnect() -> Reconnect {
    let config: Config = std::fs::read(crate::data_dir().join("config/mxu-MaaPetit.json"))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    let enabled = config
        .global
        .reconnect
        .and_then(|v| {
            v.value.or_else(|| {
                v.case_name.map(|name| {
                    matches!(
                        name.trim().to_ascii_lowercase().as_str(),
                        "yes" | "y" | "true" | "1"
                    )
                })
            })
        })
        .unwrap_or(true);
    let limits = config.global.limits.map(|l| l.values).unwrap_or_default();
    Reconnect {
        enabled,
        max_retries: limits
            .max_retries
            .as_ref()
            .and_then(Number::parse)
            .unwrap_or(3)
            .clamp(1, 20),
        max_wait_seconds: limits
            .max_wait_seconds
            .as_ref()
            .and_then(Number::parse)
            .unwrap_or(90)
            .clamp(10, 600),
    }
}
