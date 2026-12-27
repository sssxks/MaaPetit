//! The in-game day starts at 06:00 in the selected server's fixed offset.
use chrono::{DateTime, FixedOffset, TimeDelta};
use std::path::Path;

pub(super) type Stamp = DateTime<FixedOffset>;

pub(super) fn server_zone(root: &Path) -> Result<FixedOffset, String> {
    let config = maapetit_storage::read_json(&root.join("config/mxu-MaaPetit.json"))
        .map_err(|_| "无法读取服务器时间设置。")?
        .unwrap_or_default();
    let settings = &config["settings"];
    let server = settings["gameServer"]
        .as_str()
        .filter(|s| matches!(*s, "cn" | "asia" | "cht" | "us" | "eu"))
        .or_else(|| {
            let source = settings["aggregatorSource"].as_str()?;
            Some(source.strip_prefix("gameta_").unwrap_or(source))
        });
    let hours = match server {
        Some("us") => -5,
        Some("eu") => 1,
        _ => 8,
    };
    Ok(FixedOffset::east_opt(hours * 3600).unwrap())
}

pub(super) fn reset_at(now: Stamp) -> Stamp {
    (now - TimeDelta::hours(6))
        .date_naive()
        .and_hms_opt(6, 0, 0)
        .unwrap()
        .and_local_timezone(*now.offset())
        .unwrap()
}

#[cfg(test)]
#[test]
fn both_legacy_server_names_and_explicit_selection_choose_the_same_offset() {
    let root = crate::make_temp_root("legacy-server");
    std::fs::create_dir(root.join("config")).unwrap();
    let config = root.join("config/mxu-MaaPetit.json");
    for (server, source, hours) in [("", "us", -5), ("", "gameta_eu", 1), ("cn", "us", 8)] {
        let state = serde_json::json!({"settings":{"gameServer":server,"aggregatorSource":source}});
        std::fs::write(&config, state.to_string()).unwrap();
        assert_eq!(server_zone(&root).unwrap().local_minus_utc(), hours * 3600);
    }
    std::fs::remove_dir_all(root).unwrap();
}
