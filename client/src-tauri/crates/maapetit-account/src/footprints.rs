//! Footprint claims are shared by four clients of the same journal
//! (two fishing routes, each with native and Python agents).
use crate::{
    account_state,
    calendar::{reset_at, server_zone, Stamp},
};
use chrono::{DateTime, FixedOffset, NaiveTime, SecondsFormat, TimeDelta, Timelike, Utc};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const RETAIN_DAYS: usize = 14;
const DAY_MINUTES: i64 = 24 * 60;
const RESET_MINUTES: i64 = 6 * 60;
const LAST_SLOT: i64 = DAY_MINUTES - 10;
const DAILY: &str = "fishing_footprints_scheduled_claim";
const PERIODIC: &str = "fishing_footprints_periodic_claim";

#[derive(Clone, Copy)]
pub enum FootprintTiming {
    Daily(NaiveTime),
    Hourly,
    HalfHourly,
}

impl FootprintTiming {
    fn interval(self) -> Option<i64> {
        match self {
            Self::Daily(_) => None,
            Self::Hourly => Some(60),
            Self::HalfHourly => Some(30),
        }
    }

    /// Claim at most the latest elapsed slot. A periodic run never owes
    /// a slot that preceded startup, even if startup was only 1 ms late.
    fn due(self, start: Stamp, now: Stamp) -> Option<Stamp> {
        let day = reset_at(now);
        let at = match self {
            Self::Daily(time) => {
                let minutes = (i64::from(time.hour()) * 60 + i64::from(time.minute())
                    - RESET_MINUTES)
                    .rem_euclid(DAY_MINUTES);
                day + TimeDelta::minutes(minutes)
            }
            Self::Hourly | Self::HalfHourly => {
                let step = self.interval()?;
                let elapsed = (now - day).num_minutes();
                // 05:50 is the last catch-up before the next 06:00 reset.
                let minutes = if elapsed >= LAST_SLOT {
                    LAST_SLOT
                } else {
                    elapsed / step * step
                };
                let slot = day + TimeDelta::minutes(minutes);
                if slot < start {
                    return None;
                }
                slot
            }
        };
        (at <= now).then_some(at)
    }
}

/// Only a missing periodic badge or a completed trip back to the HUD
/// can advance the on-disk journal. Open/close failures use retry().
#[derive(Clone, Copy)]
pub enum FootprintResult {
    NoBadge,
    Collected { permanent: u32, daily: u32 },
}

pub struct FootprintSchedule {
    root: PathBuf,
    zone: FixedOffset,
    timing: FootprintTiming,
    start: Option<Stamp>,
    active: Option<Stamp>,
    failures: u8,
    retry_at: Option<Instant>,
    done: Option<(String, Stamp)>,
}

/// Pin the accounting day, slot and UID before opening the book. Closing it
/// may cross a day boundary or a change of the client's selected account.
pub struct FootprintVisit {
    account: String,
    at: Stamp,
}

impl FootprintSchedule {
    pub fn new(root: &Path, timing: FootprintTiming) -> Result<Self, String> {
        Ok(Self {
            root: root.to_owned(),
            zone: server_zone(root)?,
            timing,
            start: None,
            active: None,
            failures: 0,
            retry_at: None,
            done: None,
        })
    }

    pub fn pending(
        &mut self,
        utc: DateTime<Utc>,
        tick: Instant,
        account: Option<&str>,
    ) -> Result<Option<FootprintVisit>, String> {
        let now = utc.with_timezone(&self.zone);
        let Some(at) = self.timing.due(*self.start.get_or_insert(now), now) else {
            return Ok(None);
        };
        if self.active != Some(at) {
            self.active = Some(at);
            self.failures = 0;
            self.retry_at = None;
        }
        if self.failures >= 3 || self.retry_at.is_some_and(|t| tick < t) {
            return Ok(None);
        }
        let known = account.map(normalize);
        if self.done.as_ref().is_some_and(|(key, slot)| {
            known.as_ref().is_none_or(|k| k == key)
                && if self.timing.interval().is_some() {
                    *slot >= at
                } else {
                    *slot == at
                }
        }) {
            return Ok(None);
        }

        let state = maapetit_storage::read_json(&self.root.join("config/account_state.json"))?
            .unwrap_or_default();
        let account =
            known.unwrap_or_else(|| normalize(state["current_uid"].as_str().unwrap_or_default()));
        let records = &state["accounts"];
        let day = reset_at(at).date_naive().to_string();
        let slot = label(at);
        let handled = |key: &str| {
            let bucket = &records[key];
            match self.timing {
                FootprintTiming::Daily(_) => daily_done(&bucket[DAILY][&day]),
                _ => last(&bucket[PERIODIC][&day]).is_some_and(|key| key >= slot.as_str()),
            }
        };
        if handled(&account) || account.strip_prefix("CN:").is_some_and(handled) {
            self.done = Some((account, at));
            return Ok(None);
        }
        Ok(Some(FootprintVisit { account, at }))
    }

    pub fn retry(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        self.retry_at = Some(now + Duration::from_secs(60));
    }

    pub fn record(
        &mut self,
        visit: FootprintVisit,
        result: FootprintResult,
        utc: DateTime<Utc>,
    ) -> Result<(), String> {
        let FootprintVisit { account, at } = visit;
        let day = reset_at(at).date_naive().to_string();
        let time = utc
            .with_timezone(&self.zone)
            .to_rfc3339_opts(SecondsFormat::Secs, false);
        let (status, permanent, daily) = match result {
            FootprintResult::NoBadge if self.timing.interval().is_none() => {
                return Err("定时足迹需要打开手册确认。".into())
            }
            FootprintResult::NoBadge => ("no_badge", 0, 0),
            FootprintResult::Collected { permanent, daily } => ("done", permanent, daily),
        };
        account_state::update(&self.root, |state| {
            let key = if self.timing.interval().is_some() {
                PERIODIC
            } else {
                DAILY
            };
            let bucket = &mut state["accounts"][&account];
            if !bucket.is_object() {
                *bucket = json!({});
            }
            let records = &mut bucket[key];
            if !records.is_object() {
                *records = json!({});
            }
            let mut entry = json!({
                "status": status, "claimed_perm": permanent, "claimed_daily": daily, "claimed_at": time,
            });
            if let Some(interval) = self.timing.interval() {
                let slot = label(at);
                entry["last_slot_key"] = json!(last(&records[&day]).unwrap_or_default().max(&slot));
                entry["interval_minutes"] = json!(interval);
            } else {
                entry["scheduled_time"] = json!(at.format("%H:%M").to_string());
            }
            records[&day] = entry;
            if let Some(rows) = records.as_object_mut() {
                let mut days: Vec<_> = rows.keys().cloned().collect();
                days.sort_unstable();
                for old in days.iter().take(days.len().saturating_sub(RETAIN_DAYS)) {
                    rows.remove(old);
                }
            }
            Ok(())
        })?;
        self.done = Some((account, at));
        self.failures = 0;
        self.retry_at = None;
        Ok(())
    }
}

fn label(at: Stamp) -> String {
    at.format("%Y-%m-%dT%H:%M").to_string()
}

fn normalize(raw: &str) -> String {
    let key = raw.trim();
    if key.is_empty() {
        return "default".into();
    }
    if let Some(value) = key.strip_prefix("CN:") {
        let digits = value.trim();
        if digits.is_empty() || digits.len() > 32 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return "default".into();
        }
        return format!("CN:{digits}");
    }
    if (6..=32).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_digit()) {
        return format!("CN:{key}");
    }
    key.to_owned()
}

fn daily_done(entry: &Value) -> bool {
    match entry {
        Value::Object(map) => map.get("status").is_none_or(|s| s == "done"),
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64() != Some(0.),
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
    }
}

fn last(entry: &Value) -> Option<&str> {
    if entry
        .get("status")
        .is_some_and(|s| s != "done" && s != "no_badge")
    {
        return None;
    }
    entry
        .as_str()
        .or_else(|| entry["last_slot_key"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests;
