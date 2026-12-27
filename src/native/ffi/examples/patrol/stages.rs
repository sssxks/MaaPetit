//! Android elapsedRealtime timestamps in microseconds. Compare the same
//! frames across stages, including the branch that actually finished last.
use super::stats;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Scan {
    scan: u64,
    hud_only: bool,
    fast: bool,
    tracking: bool,
    prefetched: bool,
    start: u64,
    checked: u64,
    delivered: u64,
    acquired: u64,
    read: u64,
    begin: u64,
    hud: u64,
    view: u64,
    submitted: u64,
    fish: u64,
    shore_start: u64,
    prepared: u64,
    infer_start: Option<u64>,
    inferred: u64,
    shore: u64,
    joined: u64,
    decision: u64,
    dispatch: u64,
    finished: u64,
}

impl Scan {
    fn validate(&self) -> Result<()> {
        // A mirror may already have an image when capture is requested.
        // A serial shore backend can finish before submission returns.
        ensure!(
            self.delivered <= self.acquired
                && [
                    self.start,
                    self.checked,
                    self.acquired,
                    self.read,
                    self.begin,
                    self.hud,
                    self.view,
                    self.submitted,
                    self.fish,
                    self.joined,
                    self.decision,
                    self.dispatch,
                    self.finished
                ]
                .is_sorted()
                && [
                    self.view,
                    self.shore_start,
                    self.prepared,
                    self.infer_start.unwrap_or(self.prepared),
                    self.inferred,
                    self.shore,
                    self.joined
                ]
                .is_sorted(),
            "inconsistent scan timestamps at {}",
            self.scan
        );
        Ok(())
    }

    fn process(&self) -> u64 {
        self.decision - self.begin
    }
    fn result(&self) -> u64 {
        self.decision - self.start
    }
    fn delivered_age(&self) -> u64 {
        self.decision - self.delivered
    }
}

fn breakdown(rows: &[&Scan]) -> Value {
    let us = |duration: fn(&Scan) -> u64| stats(rows.iter().map(|s| duration(s)));
    json!({
        "frames": rows.len(),
        "shore_last": rows.iter().filter(|s| s.shore > s.fish).count(),
        "fast": rows.iter().filter(|s| s.fast).count(),
        "tracking": rows.iter().filter(|s| s.tracking).count(),
        "prefetched": rows.iter().filter(|s| s.prefetched).count(),
        "us": {
            "capture": us(|s| s.read - s.start),
            "process": us(Scan::process),
            "result": us(Scan::result),
            "delivered_to_decision": us(Scan::delivered_age),
            "delivered_to_dispatch": us(|s| s.dispatch - s.delivered),
            "dispatch_including_delay": us(|s| s.finished - s.dispatch),
        },
        // These intervals partition request to decision even when the
        // worker runs synchronously. Branch details below overlap them.
        "path_us": {
            "focus": us(|s| s.checked - s.start),
            "acquire": us(|s| s.acquired - s.checked),
            "read": us(|s| s.read - s.acquired),
            "queue": us(|s| s.begin - s.read),
            "hud": us(|s| s.hud - s.begin),
            "view": us(|s| s.view - s.hud),
            "submit": us(|s| s.submitted - s.view),
            "fish": us(|s| s.fish - s.submitted),
            "shore_wait": us(|s| s.shore.saturating_sub(s.fish)),
            "join": us(|s| s.joined - s.fish.max(s.shore)),
            "decision": us(|s| s.decision - s.joined),
        },
        "shore_us": {
            "start": us(|s| s.shore_start - s.view),
            "input": us(|s| s.prepared - s.shore_start),
            "queue": us(|s| s.infer_start.unwrap_or(s.prepared) - s.prepared),
            "infer": us(|s| s.inferred - s.infer_start.unwrap_or(s.prepared)),
            "mask": us(|s| s.shore - s.inferred),
        },
    })
}

pub(super) fn report(text: &str) -> Result<Value> {
    let mut scans: Vec<Scan> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let scan: Scan =
            serde_json::from_str(line).with_context(|| format!("scan line {}", i + 1))?;
        scan.validate()?;
        if let Some(last) = scans.last() {
            ensure!(
                last.scan.checked_add(1) == Some(scan.scan),
                "nonconsecutive scan at line {}",
                i + 1
            );
        }
        scans.push(scan);
    }
    let first = scans.first().context("empty scan profile")?.scan;
    let mut scene: Vec<_> = scans.iter().filter(|s| !s.hud_only).collect();
    let hud: Vec<_> = scans.iter().filter(|s| s.hud_only).collect();
    let mut tail = |key: fn(&Scan) -> u64| {
        scene.sort_unstable_by_key(|s| (key(s), s.scan));
        breakdown(&scene[scene.len() - scene.len().div_ceil(10)..])
    };
    let process = tail(Scan::process);
    let result = tail(Scan::result);
    let age = tail(Scan::delivered_age);
    Ok(json!({
        "discarded": first, "retained": scans.len(),
        "all": breakdown(&scans.iter().collect::<Vec<_>>()),
        "hud_only": breakdown(&hud),
        "scene": breakdown(&scene),
        "slowest_tenth_of_scene": {"process": process, "result": result, "delivered": age},
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_only_exposed_shore_work_and_keep_tail_frames_together() {
        let mut log = String::new();
        for i in 5..16 {
            let row = json!({
                "scan": i, "hud_only": i == 5, "fast": false, "tracking": false, "prefetched": false,
                "start": 10, "checked": 11, "delivered": 8, "acquired": 12, "read": 14,
                "begin": 15, "hud": 16, "view": 17, "submitted": 18, "fish": 21,
                "shore_start": 17, "prepared": 18, "inferred": 19, "shore": if i == 15 {25} else {20},
                "joined": if i == 15 {26} else {22}, "decision": if i == 15 {27} else {23},
                "dispatch": 28, "finished": 30,
            });
            log.push_str(&format!("{row}\n"));
        }
        let profile = report(&log).unwrap();
        assert_eq!(profile["discarded"], 5);
        assert_eq!(profile["scene"]["frames"], 10);
        let tail = &profile["slowest_tenth_of_scene"]["result"];
        assert_eq!(tail["frames"], 1);
        assert_eq!(tail["path_us"]["shore_wait"]["sum"], 4);
        assert_eq!(tail["us"]["delivered_to_decision"]["mean"], 19);
        let path: u64 = tail["path_us"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v["sum"].as_u64().unwrap())
            .sum();
        assert_eq!(path, 17);
        assert!(report(&log.replace("\"joined\":26", "\"joined\":24")).is_err());
    }
}
