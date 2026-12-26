use super::{store, Catch, CatchKind, FishingEvent, Rarity, SessionEnd};
use crate::ledger::Ledger;
use chrono::{DateTime, FixedOffset, SecondsFormat, TimeDelta, Timelike, Utc};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

type Stamp = DateTime<FixedOffset>;
type Result<T = ()> = std::result::Result<T, String>;

impl CatchKind {
    pub(super) fn store(self) -> Ledger {
        if self == Self::Fishing {
            Ledger::Fishing
        } else {
            Ledger::Harvest
        }
    }
    pub(super) fn scene(self) -> &'static str {
        match self {
            Self::Fishing => "fish",
            Self::Shore => "shore",
            Self::Insect => "insect",
        }
    }
    pub(super) fn names(self) -> &'static str {
        if self == Self::Fishing {
            "fish"
        } else {
            "species"
        }
    }
    pub(super) fn rare(self) -> &'static str {
        if self == Self::Fishing {
            "fish_rarity"
        } else {
            "species_rarity"
        }
    }
    pub(super) fn radiant(self) -> &'static str {
        if self == Self::Fishing {
            "radiant_fish"
        } else {
            "radiant_species"
        }
    }
}
fn server_zone(root: &Path) -> Result<FixedOffset> {
    let config = maapetit_storage::read_json(&root.join("config/mxu-MaaPetit.json"))
        .map_err(|_| "无法读取服务器时间设置。")?
        .unwrap_or_default();
    let settings = &config["settings"];
    let server = settings["gameServer"]
        .as_str()
        .filter(|s| matches!(*s, "cn" | "asia" | "cht" | "us" | "eu"))
        .or_else(|| {
            settings["aggregatorSource"]
                .as_str()?
                .strip_prefix("gameta_")
        });
    let hours = match server {
        Some("us") => -5,
        Some("eu") => 1,
        _ => 8,
    };
    Ok(FixedOffset::east_opt(hours * 3600).unwrap())
}
fn reset_at(now: Stamp) -> Stamp {
    (now - TimeDelta::hours(6))
        .date_naive()
        .and_hms_opt(6, 0, 0)
        .unwrap()
        .and_local_timezone(*now.offset())
        .unwrap()
}
/// Resolve the same 06:00 game day used for writes, independent of the host timezone.
pub fn catch_day(root: &Path, now: DateTime<Utc>) -> Result<String> {
    Ok(reset_at(now.with_timezone(&server_zone(root)?))
        .date_naive()
        .to_string())
}

fn iso(now: Stamp) -> String {
    now.to_rfc3339_opts(SecondsFormat::Millis, false)
}
fn inc(value: &mut Value) {
    *value = json!(value.as_u64().unwrap_or_default() + 1);
}

struct Segment {
    day: String,
    id: String,
    entry: Value,
    active: [f64; 24],
    last: Stamp,
    previous: Option<Value>,
}
impl Segment {
    fn new(kind: CatchKind, mode: &str, meta: Value, now: Stamp) -> Self {
        let day = reset_at(now).date_naive().to_string();
        let prefix = if kind == CatchKind::Fishing {
            mode
        } else {
            kind.scene()
        };
        let id = format!(
            "{prefix}-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..10]
        );
        let mut entry = json!({
            "session_id":id,"mode":mode,"meta":meta,"app_version":env!("CARGO_PKG_VERSION"),
            "started_at":iso(now),"catches":0,"purple_catches":0,"gold_rarity_catches":0,
            "radiant_catches":0,"new_catches":0,"unidentified_catches":0,"hourly":{}
        });
        entry[kind.names()] = json!({});
        if kind == CatchKind::Fishing {
            entry["id"] = json!(format!("{day}-{id}"));
            entry["record_harvest"] = json!(true);
            for key in [
                "casts",
                "eats",
                "timeouts",
                "escaped",
                "red_pauses",
                "gold_catches",
            ] {
                entry[key] = json!(0);
            }
        } else {
            entry["id"] = json!(id);
            entry["kind"] = json!(kind.scene());
        }
        Self {
            day,
            id,
            entry,
            active: [0.; 24],
            last: now,
            previous: None,
        }
    }
    fn advance(&mut self, now: Stamp, active: f64) {
        let mut start = self.last;
        let wall = (now - start).num_milliseconds();
        if wall <= 0 {
            self.active[now.hour() as usize] += active;
        } else {
            while start < now {
                let next = (start
                    .date_naive()
                    .and_hms_opt(start.hour(), 0, 0)
                    .unwrap()
                    .and_local_timezone(*start.offset())
                    .unwrap()
                    + TimeDelta::hours(1))
                .min(now);
                self.active[start.hour() as usize] +=
                    active * (next - start).num_milliseconds() as f64 / wall as f64;
                start = next;
            }
        }
        self.last = now;
    }
}

/// One native action, pinned to an explicit journal owner. No active-account
/// lookup or automatic migration is allowed after the action has started.
pub struct CatchSession {
    root: PathBuf,
    owner: String,
    kind: CatchKind,
    mode: String,
    current: Segment,
    tick: Instant,
    closed: bool,
    commits: Vec<Value>,
}
impl CatchSession {
    pub fn start(
        root: &Path,
        key: &str,
        kind: CatchKind,
        mode: &str,
        run_id: &str,
        task_id: i64,
    ) -> Result<Self> {
        kind.store().path(root, key)?;
        if kind == CatchKind::Fishing
            && !matches!(
                mode,
                "spot" | "coastal" | "bazaar_bridge" | "inland_lake" | "assist"
            )
        {
            return Err("无效的钓鱼模式。".into());
        }
        if mode.is_empty() || mode.len() > 32 {
            return Err("无效的收获模式。".into());
        }
        let meta = json!({"maa_run_id":run_id,"maa_task_id":task_id});
        let now = Utc::now().with_timezone(&server_zone(root)?);
        Ok(Self {
            root: root.to_owned(),
            owner: key.into(),
            kind,
            mode: mode.into(),
            current: Segment::new(kind, mode, meta, now),
            tick: Instant::now(),
            closed: false,
            commits: vec![],
        })
    }
    pub fn id(&self) -> &str {
        &self.current.id
    }
    pub fn account_key(&self) -> &str {
        &self.owner
    }
    pub fn count(&self) -> u64 {
        self.current.entry["catches"].as_u64().unwrap()
    }
    pub fn take_commits(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.commits)
    }
    pub fn activity(&self) -> Option<Value> {
        let entry = self.current.previous.as_ref()?;
        let names = entry[self.kind.names()].as_object()?;
        let mut top = names.iter().collect::<Vec<_>>();
        top.sort_by_key(|(_, n)| std::cmp::Reverse(n.as_u64()));
        top.truncate(4);
        Some(
            json!({"caught":entry["catches"]!=0,"sessionId":entry["session_id"],"revision":entry["revision"],
            "name":entry["last_catch"]["name"].as_str().unwrap_or_default(),"catches":entry["catches"],
            "species":names.len(),"gold":entry["gold_rarity_catches"],"purple":entry["purple_catches"],
            "radiant":entry["radiant_catches"],"discoveries":entry["new_catches"],"top":top}),
        )
    }
    fn check(&self) -> Result {
        if self.closed {
            Err("统计会话已结束。".into())
        } else {
            Ok(())
        }
    }
    fn advance(&mut self) -> Result {
        self.check()?;
        let now = Utc::now().with_timezone(self.current.last.offset());
        self.advance_to(now, Instant::now())
    }
    fn advance_to(&mut self, now: Stamp, tick: Instant) -> Result {
        let active = tick.duration_since(self.tick).as_secs_f64();
        let start = reset_at(now);
        let last = self.current.last;
        if start > last {
            let cutoff = reset_at(last) + TimeDelta::days(1);
            let wall = (now - last).as_seconds_f64();
            let saved = self.current.active;
            self.current
                .advance(cutoff, active * (cutoff - last).as_seconds_f64() / wall);
            if let Err(error) = self.persist(Some(SessionEnd::Completed), "跨日切换") {
                self.current.active = saved;
                self.current.last = last;
                return Err(error);
            }
            self.current = Segment::new(
                self.kind,
                &self.mode,
                self.current.entry["meta"].clone(),
                start,
            );
            self.current
                .advance(now, active * (now - start).as_seconds_f64() / wall);
        } else {
            self.current.advance(now.max(last), active);
        }
        self.tick = tick;
        Ok(())
    }
    /// A failed disk write retains the observation for flush(), not a second record().
    pub fn record(&mut self, catch: Catch) -> Result {
        self.advance()?;
        self.note(catch);
        self.persist(None, "")
    }
    fn note(&mut self, catch: Catch) {
        let now = self.current.last;
        let e = &mut self.current.entry;
        let name = catch
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= 24 && !s.contains(char::is_control))
            .unwrap_or_default();
        inc(&mut e["catches"]);
        inc(&mut e["hourly"][format!("{:02}", now.hour())]["catches"]);
        if self.kind == CatchKind::Fishing && catch.is_gold {
            inc(&mut e["gold_catches"]);
        }
        if catch.is_new {
            inc(&mut e["new_catches"]);
        }
        if catch.radiant {
            inc(&mut e["radiant_catches"]);
        }
        match catch.rarity {
            Rarity::Gold => inc(&mut e["gold_rarity_catches"]),
            Rarity::Purple => inc(&mut e["purple_catches"]),
            _ => {}
        }
        if name.is_empty() {
            inc(&mut e["unidentified_catches"]);
        } else {
            inc(&mut e[self.kind.names()][name]);
            if catch.radiant {
                inc(&mut e[self.kind.radiant()][name]);
            }
            if catch.rarity != Rarity::Normal && e[self.kind.rare()][name] != "gold" {
                e[self.kind.rare()][name] = json!(catch.rarity);
            }
        }
        let mut last = json!({"name":name,"time":iso(now),"rarity":catch.rarity,"radiant":catch.radiant,"is_new":catch.is_new});
        if self.kind == CatchKind::Fishing {
            last["cast_no"] = json!(e["casts"].as_u64().max(e["catches"].as_u64()));
        }
        e["last_catch"] = last;
    }
    pub fn upgrade(&mut self, name: &str, radiant: bool, is_new: bool) -> Result {
        self.check()?;
        let e = &mut self.current.entry;
        if name.is_empty() || e["last_catch"]["name"] != name {
            return Err("收获记录与最近一次捕获不符。".into());
        }
        let radiant = radiant && e["last_catch"]["radiant"] != true;
        let is_new = is_new && e["last_catch"]["is_new"] != true;
        if radiant {
            inc(&mut e["radiant_catches"]);
            inc(&mut e[self.kind.radiant()][name]);
            e["last_catch"]["radiant"] = json!(true);
        }
        if is_new {
            inc(&mut e["new_catches"]);
            e["last_catch"]["is_new"] = json!(true);
        }
        if radiant || is_new {
            self.persist(None, "")
        } else {
            Ok(())
        }
    }
    pub fn fishing_event(&mut self, event: FishingEvent) -> Result {
        if self.kind != CatchKind::Fishing {
            return Err("当前不是钓鱼会话。".into());
        }
        self.advance()?;
        let key = match event {
            FishingEvent::Cast => "casts",
            FishingEvent::Eat => "eats",
            FishingEvent::Timeout => "timeouts",
            FishingEvent::Escape => "escaped",
            FishingEvent::RedPause => "red_pauses",
        };
        inc(&mut self.current.entry[key]);
        self.persist(None, "")
    }
    pub fn flush(&mut self) -> Result {
        self.advance()?;
        self.persist(None, "")
    }
    pub fn finish(&mut self, status: SessionEnd, reason: &str) -> Result {
        if self.closed {
            return Ok(());
        }
        self.advance()?;
        self.persist(Some(status), reason)?;
        self.closed = true;
        Ok(())
    }
    fn persist(&mut self, status: Option<SessionEnd>, reason: &str) -> Result {
        if self.count() == 0
            && self.current.entry["casts"].as_u64().unwrap_or_default() == 0
            && self.mode != "beachcombing"
        {
            return Ok(());
        }
        let segment = &mut self.current;
        let mut entry = segment.entry.clone();
        for (i, seconds) in segment.active.iter().enumerate() {
            let key = format!("{i:02}");
            let catches = entry["hourly"][&key]["catches"]
                .as_u64()
                .unwrap_or_default();
            let active = seconds.round() as u64;
            if catches + active > 0 {
                entry["hourly"][key] = json!({"catches":catches,"active_secs":active});
            }
        }
        entry["duration_secs"] = json!((segment.active.iter().sum::<f64>().round() as u64).max(1));
        entry["updated_at"] = json!(iso(segment.last));
        entry["status"] = status.map_or(json!("running"), |s| json!(s));
        entry["ended_at"] = json!(status.map(|_| iso(segment.last)));
        entry["stop_reason"] = json!(reason.chars().take(80).collect::<String>());
        if let Some(end) = status {
            let (code, value) = settled(end, reason);
            entry["reason_code"] = json!(code);
            if let Some(value) = value {
                entry["reason_value"] = json!(value);
            }
        }
        let previous = segment.previous.as_ref().unwrap_or(&Value::Null);
        let revision = previous["revision"].as_u64().unwrap_or(0) + 1;
        entry["revision"] = json!(revision);
        store::save(&self.root, &self.owner, self.kind, &segment.day, &entry)?;
        if status != Some(SessionEnd::Failed) {
            let why = if status.is_some() {
                if reason == "跨日切换" {
                    "rollover"
                } else {
                    "finish"
                }
            } else if entry["catches"].as_u64().unwrap_or_default()
                > previous["catches"].as_u64().unwrap_or_default()
            {
                "catch"
            } else if ["new_catches", "radiant_catches"].iter().any(|&k| {
                entry[k].as_u64().unwrap_or_default() > previous[k].as_u64().unwrap_or_default()
            }) {
                "upgrade"
            } else {
                "progress"
            };
            let mut stats = json!({});
            for k in store::counters(self.kind).chain(["red_pauses"]) {
                if entry[k].is_u64() {
                    stats[k] = entry[k].clone();
                }
            }
            self.commits.push(json!({"v":1,"kind":"harvest.session_committed","event_id":format!("{}:{revision}",segment.id),
                "occurred_at":iso(segment.last),"data":{"session_id":segment.id,"revision":revision,"day_key":segment.day,
                "scene":self.kind.scene(),"reason":why,"status":entry["status"],"stats":stats}}));
        }
        segment.previous = Some(entry);
        Ok(())
    }
}

fn settled(end: SessionEnd, reason: &str) -> (&'static str, Option<u64>) {
    if !matches!(end, SessionEnd::Completed | SessionEnd::Stopped) {
        return ("unknown", None);
    }
    for (prefix, suffix, code) in [
        ("已钓够 ", " 条", "catch_limit"),
        ("已达到 ", " 分钟", "time_limit"),
    ] {
        if let Some(n) = reason
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0)
        {
            return (code, Some(n));
        }
    }
    (
        match reason {
            "手动停止" => "manual",
            "体力耗尽" => "stamina",
            "快捷栏已无食物" => "food_depleted",
            "快捷栏未配置食物" => "food_unassigned",
            "联机生机值已耗尽" => "coop_energy",
            _ => "unknown",
        },
        None,
    )
}

#[cfg(test)]
mod tests;
