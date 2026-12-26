use super::CatchKind;
use crate::{fishing_stats, harvest_stats};
use serde_json::{json, Value};
use std::path::Path;

pub(super) fn counters(kind: CatchKind) -> impl Iterator<Item = &'static str> {
    [
        "catches",
        "purple_catches",
        "gold_rarity_catches",
        "radiant_catches",
        "new_catches",
        "unidentified_catches",
        "duration_secs",
    ]
    .into_iter()
    .chain(
        ["casts", "gold_catches", "eats", "escaped", "timeouts"]
            .into_iter()
            .filter(move |_| kind == CatchKind::Fishing),
    )
}

const DAMAGED: &str = "统计记录格式不兼容，已保留原文件。";

pub(super) fn save(
    root: &Path,
    owner: &str,
    kind: CatchKind,
    day: &str,
    entry: &Value,
) -> Result<(), String> {
    let store = kind.store();
    let path = store.path(root, owner)?;
    std::fs::create_dir_all(store.dir(root)).map_err(|_| "无法创建统计目录。")?;
    let _lock = store.lock(root)?;
    let mut doc = match maapetit_storage::read_json(&path).map_err(|_| "无法读取统计记录。")?
    {
        Some(doc) if store.supports(&doc, owner) => doc,
        Some(_) => return Err(DAMAGED.into()),
        None if kind == CatchKind::Fishing => fishing_stats::empty_stats(owner),
        None => harvest_stats::empty_stats(owner),
    };
    doc["account_key"] = json!(owner);
    let ledger = if kind == CatchKind::Fishing {
        &mut doc
    } else {
        let key = kind.scene();
        if doc["kinds"].get(key).is_none() {
            doc["kinds"][key] = harvest_stats::empty_kind_ledger();
        }
        &mut doc["kinds"][key]
    };
    if !ledger["days"].is_object() {
        return Err(DAMAGED.into());
    }
    if entry["revision"] == 1 {
        restore_summaries(ledger, kind)?;
    }
    let data = object(&mut ledger["days"][day])?;
    if !data.as_object().unwrap().contains_key("sessions") {
        data["sessions"] = json!([]);
    }
    let sessions = data
        .get_mut("sessions")
        .and_then(Value::as_array_mut)
        .ok_or(DAMAGED)?;
    let previous = if let Some(old) = sessions
        .iter_mut()
        .find(|e| e["session_id"] == entry["session_id"])
    {
        if old["revision"].as_u64().and_then(|r| r.checked_add(1)) != entry["revision"].as_u64()
            || old["status"] != "running"
            || old["meta"] != entry["meta"]
        {
            return Err("统计记录已被其他任务修改。".into());
        }
        let prior = old.clone();
        old.as_object_mut()
            .ok_or(DAMAGED)?
            .extend(entry.as_object().unwrap().clone());
        prior
    } else {
        if entry["revision"] != 1 {
            return Err("原会话已清除，不再恢复旧数据。".into());
        }
        sessions.push(entry.clone());
        Value::Null
    };
    update(ledger, kind, day, &previous, entry)?;
    // A running session's hourly rate can fall as the elapsed time grows.
    // Keeping the old maximum would preserve a rate no session ever finished with.
    let best = ledger["days"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|day| day["sessions"].as_array())
        .flatten()
        .filter_map(|s| {
            let duration = s["duration_secs"].as_u64()?;
            let catches = s["catches"].as_u64()?;
            (duration >= 180 && catches >= 3)
                .then(|| (catches as f64 * 36000.0 / duration as f64).round_ties_even() / 10.)
        })
        .fold(0.0, f64::max);
    ledger["totals"]["best_catches_per_hour"] = json!(best);
    doc["updated_at"] = entry["updated_at"].clone();
    let bytes = serde_json::to_vec(&doc).map_err(|_| "统计记录编码失败。")?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("统计文件过大。".into());
    }
    fishing_stats::write_atomic_with_retry(&path, &bytes).map_err(|_| "保存统计记录失败。".into())
}

fn object(v: &mut Value) -> Result<&mut Value, String> {
    if v.is_null() {
        *v = json!({});
    }
    if !v.is_object() {
        return Err(DAMAGED.into());
    }
    Ok(v)
}
fn count(v: &Value) -> Result<u64, String> {
    if v.is_null() {
        return Ok(0);
    }
    v.as_u64()
        .or_else(|| v.as_str()?.parse().ok())
        .ok_or_else(|| DAMAGED.into())
}
fn add(v: &mut Value, n: u64) -> Result<(), String> {
    *v = json!(count(v)?.checked_add(n).ok_or(DAMAGED)?);
    Ok(())
}
fn delta(a: &Value, b: &Value) -> Result<u64, String> {
    count(b)?
        .checked_sub(count(a)?)
        .ok_or_else(|| DAMAGED.into())
}
fn latest(v: &mut Value, stamp: &Value) {
    if v.as_str() < stamp.as_str() {
        *v = stamp.clone();
    }
}
fn promote(v: &mut Value, rarity: &Value) {
    if rarity == "gold" || v.is_null() {
        *v = rarity.clone();
    }
}

// Older exports can have session rows but no materialized day or lifetime
// totals. Never replace an existing count: archived rows may no longer be here.
fn restore_summaries(ledger: &mut Value, kind: CatchKind) -> Result<(), String> {
    fn fill(destination: &mut Value, source: Value) {
        if destination.is_null() {
            *destination = source;
        } else if let (Some(fields), Value::Object(rebuilt)) = (destination.as_object_mut(), source)
        {
            for (key, value) in rebuilt {
                fill(fields.entry(key).or_insert(Value::Null), value);
            }
        }
    }
    let days = ledger["days"].as_object().ok_or(DAMAGED)?;
    let missing_totals = ledger["totals"]["total_sessions"].is_null()
        || ledger["totals"]["total_catches"].is_null()
        || ledger["totals"][kind.names()].is_null();
    let mut rebuilt = json!({});
    for (day, data) in days {
        if !missing_totals
            && !data["summary"]["sessions"].is_null()
            && !data["summary"]["catches"].is_null()
            && !data[kind.names()].is_null()
        {
            continue;
        }
        for row in data["sessions"].as_array().into_iter().flatten() {
            if !row.is_object() {
                return Err(DAMAGED.into());
            }
            update(&mut rebuilt, kind, day, &Value::Null, row)?;
        }
    }
    if !missing_totals {
        // We only projected incomplete days, so their sum is not a lifetime total.
        rebuilt.as_object_mut().unwrap().remove("totals");
    }
    fill(ledger, rebuilt);
    Ok(())
}

// A snapshot replaces only its previous contribution. This also preserves
// aggregates from old ledgers that no longer contain every original session.
fn update(
    ledger: &mut Value,
    kind: CatchKind,
    day: &str,
    old: &Value,
    new: &Value,
) -> Result<(), String> {
    let mut daily = ledger["days"][day].take();
    let total = object(&mut ledger["totals"])?;
    let summary = object(&mut daily["summary"])?;
    let first = u64::from(old.is_null());
    let completed = u64::from(new["status"].is_null() || new["status"] == "completed");
    if first == 1 && count(&summary["sessions"])? == 0 {
        add(&mut total["active_days"], 1)?;
    }
    add(&mut summary["sessions"], first)?;
    add(&mut summary["completed_sessions"], completed)?;
    add(&mut total["total_sessions"], first)?;
    add(&mut total["completed_sessions"], completed)?;
    if new["started_at"].is_string()
        && (total["first_recorded_at"].is_null()
            || total["first_recorded_at"].as_str() > new["started_at"].as_str())
    {
        total["first_recorded_at"] = new["started_at"].clone();
    }
    for key in counters(kind) {
        let diff = delta(&old[key], &new[key])?;
        add(&mut summary[key], diff)?;
        add(&mut total[format!("total_{key}")], diff)?;
    }
    if kind == CatchKind::Fishing {
        let mode = new["mode"].as_str().unwrap_or("spot");
        for dest in [summary, &mut *total] {
            let bucket = object(&mut object(&mut dest["by_mode"])?[mode])?;
            add(&mut bucket["sessions"], first)?;
            add(&mut bucket["completed"], completed)?;
            for key in counters(kind) {
                add(&mut bucket[key], delta(&old[key], &new[key])?)?;
            }
            latest(&mut bucket["last_run_at"], &new["updated_at"]);
        }
    }
    for (hour, values) in new["hourly"].as_object().into_iter().flatten() {
        let bucket = object(&mut object(&mut daily["hourly"])?[hour])?;
        for key in ["active_secs", "catches"] {
            add(
                &mut bucket[key],
                delta(&old["hourly"][hour][key], &values[key])?,
            )?;
        }
    }
    let names = kind.names();
    object(&mut daily[names])?;
    for (name, qty) in new[names].as_object().into_iter().flatten() {
        let rec = object(&mut object(&mut total[names])?[name])?;
        let diff = delta(&old[names][name], qty)?;
        add(&mut daily[names][name], diff)?;
        add(&mut rec["count"], diff)?;
        latest(&mut rec["last_caught_at"], &new["updated_at"]);
        let radiant = kind.radiant();
        if let Some(value) = new[radiant].get(name) {
            let diff = delta(&old[radiant][name], value)?;
            add(&mut object(&mut daily[radiant])?[name], diff)?;
            add(&mut rec["radiant_count"], diff)?;
        }
        let rare = kind.rare();
        if let Some(tier) = new[rare].get(name) {
            promote(&mut object(&mut daily[rare])?[name], tier);
            promote(&mut rec["rarity"], tier);
        }
    }
    if new["last_catch"]["time"].as_str().is_some()
        && new["last_catch"]["time"].as_str() >= daily["last_catch"]["time"].as_str()
    {
        daily["last_catch"] = new["last_catch"].clone();
    }
    ledger["days"][day] = daily;
    Ok(())
}
