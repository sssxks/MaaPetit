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
    sequence: Option<u64>,
    image_ns: Option<i64>,
    changed: Option<u16>,
    moving: Option<bool>,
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
    fish_resolved: Option<u64>,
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
        ensure!(
            self.changed.is_none_or(|n| n <= 24 * 12)
                && self.sequence.is_some() == self.image_ns.is_some(),
            "invalid mirror sample at {}",
            self.scan
        );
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
                .is_sorted()
                && self.fish_resolved.is_none_or(|resolved| {
                    !self.hud_only
                        && !self.fast
                        && [
                            self.submitted,
                            self.shore_start,
                            self.shore,
                            resolved,
                            self.fish,
                        ]
                        .is_sorted()
                }),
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

/// Count pairs in the original order, never across HUD-only scans or a
/// break for casting. Keep slow captures and dispatches in the denominator.
fn cadence(scans: &[Scan], moving_only: bool) -> Value {
    let pairs = scans
        .windows(2)
        .map(|pair| (&pair[0], &pair[1]))
        .filter(|(a, b)| !a.hud_only && !b.hud_only);
    let mut gaps = 0;
    let mut decisions = Vec::new();
    let mut images = Vec::new();
    let mut changes = Vec::new();
    let mut sample_us = 0;
    let mut skipped = 0;
    for (a, b) in pairs {
        if moving_only && a.moving != Some(true) {
            continue;
        }
        if !moving_only && b.start.saturating_sub(a.finished) > 150_000 {
            gaps += 1;
            continue;
        }
        let delta = b.decision.saturating_sub(a.decision);
        decisions.push(delta);
        if let Some(n) = b.changed {
            sample_us += delta;
            changes.push(u64::from(n));
        }
        if let Some((left, right)) = a.sequence.zip(b.sequence) {
            skipped += right.saturating_sub(left).saturating_sub(1);
        }
        // Image timestamps have a producer-specific epoch. Only subtract
        // timestamps from that producer, never elapsedRealtime or uptime.
        if let Some((left, right)) = a.image_ns.zip(b.image_ns)
            && left > 0
            && right >= left
        {
            images.push((right - left) as u64 / 1000);
        }
    }
    let rate = |n, us| (us > 0).then(|| n as f64 * 1e6 / us as f64);
    let hz = rate(decisions.len(), decisions.iter().sum::<u64>());
    let repeats = changes.iter().filter(|&&n| n == 0).count();
    json!({
        "gaps": gaps, "decision_hz": hz, "decision_interval_us": stats(decisions.into_iter()),
        "changed_hz": rate(changes.len()-repeats, sample_us), "repeated_samples": repeats,
        "changed_pixels": stats(changes.into_iter()), "skipped_deliveries": skipped,
        "image_interval_us": stats(images.into_iter()),
    })
}

fn breakdown(rows: &[&Scan]) -> Value {
    let us = |duration: fn(&Scan) -> u64| stats(rows.iter().map(|s| duration(s)));
    let pair = |duration: fn(&Scan, u64) -> u64| {
        stats(
            rows.iter()
                .filter_map(|s| s.fish_resolved.map(|t| duration(s, t))),
        )
    };
    // Both clocks follow the same path once the consumer owns the frame.
    let read = us(|s| s.read - s.acquired);
    let queue = us(|s| s.begin - s.read);
    let hud = us(|s| s.hud - s.begin);
    let view = us(|s| s.view - s.hud);
    let models = us(|s| s.fish.max(s.shore) - s.view);
    let join = us(|s| s.joined - s.fish.max(s.shore));
    let decision = us(|s| s.decision - s.joined);
    json!({
        "frames": rows.len(),
        "shore_last": rows.iter().filter(|s| s.shore > s.fish).count(),
        "fast": rows.iter().filter(|s| s.fast).count(),
        "tracking": rows.iter().filter(|s| s.tracking).count(),
        "prefetched": rows.iter().filter(|s| s.prefetched).count(),
        "us": {
            "delivered_to_decision": us(Scan::delivered_age),
            "delivered_to_begin": us(|s| s.begin - s.delivered),
            "capture": us(|s| s.read - s.start),
            "process": us(Scan::process),
            "models": models,
            "result": us(Scan::result),
            "delivered_to_dispatch": us(|s| s.dispatch - s.delivered),
            "dispatch_including_delay": us(|s| s.finished - s.dispatch),
        },
        // A callback can precede a request. Include that residence time
        // and count the two overlapping models only once.
        "delivery_path_us": {
            "pickup": us(|s| s.acquired - s.delivered),
            "read": read,
            "queue": queue,
            "hud": hud,
            "view": view,
            "models": models,
            "join": join,
            "decision": decision,
        },
        // These intervals partition request to decision even when the
        // worker runs synchronously. Branch details below overlap them.
        "path_us": {
            "focus": us(|s| s.checked - s.start),
            "acquire": us(|s| s.acquired - s.checked),
            "read": read,
            "queue": queue,
            "hud": hud,
            "view": view,
            "submit": us(|s| s.submitted - s.view),
            "fish": us(|s| s.fish - s.submitted),
            "shore_wait": us(|s| s.shore.saturating_sub(s.fish)),
            "join": join,
            "decision": decision,
        },
        "shore_us": {
            "start": us(|s| s.shore_start - s.view),
            "input": us(|s| s.prepared - s.shore_start),
            "queue": us(|s| s.infer_start.unwrap_or(s.prepared) - s.prepared),
            "infer": us(|s| s.inferred - s.infer_start.unwrap_or(s.prepared)),
            "mask": us(|s| s.shore - s.inferred),
        },
        // For a paired scan, these disjoint intervals partition "fish".
        // A late wait includes only time still exposed after the mask.
        "pair_us": {
            "input_and_submit": pair(|s, _| s.shore_start - s.submitted),
            "segment": pair(|s, _| s.shore - s.shore_start),
            "wait": pair(|s, resolved| resolved - s.shore),
            "decode_and_return": pair(|s, resolved| s.fish - resolved),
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
    let after_hud: Vec<_> = scans
        .windows(2)
        .filter(|pair| pair[0].hud_only && !pair[1].hud_only)
        .map(|pair| &pair[1])
        .collect();
    let (fast, full): (Vec<_>, Vec<_>) = scene.iter().copied().partition(|s| s.fast);
    let mut tail = |key: fn(&Scan) -> u64| {
        scene.sort_unstable_by_key(|s| (key(s), s.scan));
        breakdown(&scene[scene.len() - scene.len().div_ceil(10)..])
    };
    let process = tail(Scan::process);
    let result = tail(Scan::result);
    let age = tail(Scan::delivered_age);
    Ok(json!({
        "discarded": first, "retained": scans.len(),
        "cadence": cadence(&scans, false),
        "moving_cadence": scans.iter().any(|s| s.moving.is_some()).then(|| cadence(&scans, true)),
        "all": breakdown(&scans.iter().collect::<Vec<_>>()),
        "hud_only": breakdown(&hud),
        "after_hud": breakdown(&after_hud),
        "scene": breakdown(&scene),
        "by_resolution": {"full": breakdown(&full), "fast": breakdown(&fast)},
        "slowest_tenth_of_scene": {"process": process, "result": result, "delivered": age},
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_delivery_and_screen_changes_are_different_clocks() {
        let scan = |i, t, seq, changed| {
            serde_json::from_value(json!({
                "scan": i, "hud_only": false, "fast": false, "tracking": false, "prefetched": false,
                "start": t, "checked": t, "delivered": t, "acquired": t, "read": t,
                "begin": t, "hud": t, "view": t, "submitted": t, "fish": t,
                "shore_start": t, "prepared": t, "inferred": t, "shore": t,
                "joined": t, "decision": t, "dispatch": t, "finished": t,
                "sequence": seq, "image_ns": 12345_i64 + seq * 15_000_000_i64, "changed": changed,
            }))
            .unwrap()
        };
        let mut samples: [Scan; 4] = [
            scan(0, 0, 1, None),
            scan(1, 20_000, 2, Some(0)),
            scan(2, 50_000, 4, Some(80)),
            scan(3, 2_000_000, 100, Some(288)),
        ];
        let result = cadence(&samples, false);
        assert_eq!(result["decision_hz"], 40.0);
        assert_eq!(result["changed_hz"], 20.0);
        assert_eq!(result["repeated_samples"], 1);
        assert_eq!(result["gaps"], 1);
        assert_eq!(result["skipped_deliveries"], 1);
        assert_eq!(result["image_interval_us"]["p50"], 22_500);
        samples[1].moving = Some(false);
        samples[2].moving = Some(true);
        // A slow movement must not be discarded as a planned pause.
        assert_eq!(
            cadence(&samples, true)["decision_interval_us"]["sum"],
            1_950_000
        );
    }

    #[test]
    fn count_only_exposed_shore_work_and_keep_tail_frames_together() {
        let mut log = String::new();
        for i in 5..16 {
            let row = json!({
                "scan": i, "hud_only": i == 5, "fast": i == 15, "tracking": false, "prefetched": false,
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
        assert_eq!(profile["after_hud"]["frames"], 1);
        let groups = &profile["by_resolution"];
        assert_eq!(groups["full"]["frames"], 9);
        assert_eq!(groups["full"]["us"]["models"]["mean"], 4);
        assert_eq!(groups["fast"]["us"]["models"]["sum"], 8);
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
        let delivered = &profile["slowest_tenth_of_scene"]["delivered"];
        assert_eq!(delivered["us"]["delivered_to_begin"]["p90"], 7);
        assert_eq!(delivered["delivery_path_us"]["pickup"]["sum"], 4);
        let after_receipt: u64 = delivered["delivery_path_us"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v["sum"].as_u64().unwrap())
            .sum();
        assert_eq!(after_receipt, 19);
        assert!(report(&log.replace("\"joined\":26", "\"joined\":24")).is_err());
    }

    #[test]
    fn paired_wait_begins_after_the_shore_mask() {
        let mut sample = json!({
            "scan": 0, "hud_only": false, "fast": false, "tracking": false, "prefetched": false,
            "start": 10, "checked": 11, "delivered": 8, "acquired": 12, "read": 14,
            "begin": 15, "hud": 16, "view": 17, "submitted": 18,
            "shore_start": 21, "prepared": 25, "inferred": 36, "shore": 40,
            "fish_resolved": 43, "fish": 47, "joined": 48, "decision": 49,
            "dispatch": 50, "finished": 53,
        });
        let profile = report(&sample.to_string()).unwrap();
        let pair = &profile["scene"]["pair_us"];
        assert_eq!(pair["input_and_submit"]["sum"], 3);
        assert_eq!(pair["segment"]["sum"], 19);
        assert_eq!(pair["wait"]["sum"], 3);
        assert_eq!(pair["decode_and_return"]["sum"], 4);
        sample["fish_resolved"] = json!(39);
        assert!(report(&sample.to_string()).is_err());
    }
}
