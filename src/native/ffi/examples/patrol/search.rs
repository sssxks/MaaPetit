//! Compare counters at consecutive releases. A missing snapshot must never
//! transfer a correction from the previous cast to the next fish.
use super::{Cast, stats};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default, Deserialize, Serialize)]
struct Corrections {
    casts: u64,
    extra_ms: u64,
    paired: u64,
    from_px: u64,
    to_px: u64,
}

impl Corrections {
    fn consistent(&self, last: &Self) -> bool {
        self.casts >= last.casts
            && self.paired >= last.paired
            && self.paired - last.paired <= self.casts - last.casts
            && self.extra_ms >= last.extra_ms
            && self.from_px >= last.from_px
            && self.to_px >= last.to_px
    }
}

/// A trial assignment applies to the next release only. A terminal
/// snapshot can contain the last assignment again and is not a new trial.
#[derive(Deserialize)]
struct Depth {
    raised: bool,
    later: u32,
}

#[derive(Default, Deserialize, Serialize)]
struct Snapshot {
    frames: u64,
    with_shadows: u64,
    edge: Corrections,
    tail: Corrections,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    patrol: Option<BTreeMap<String, u64>>,
    #[serde(skip_serializing)]
    depth: Option<Depth>,
    #[serde(flatten)]
    stages: BTreeMap<String, u64>,
}

impl Snapshot {
    fn consistent(&self, last: &Self) -> bool {
        self.frames >= last.frames
            && self.with_shadows >= last.with_shadows
            && self.with_shadows - last.with_shadows <= self.frames - last.frames
            && self.edge.consistent(&last.edge)
            && self.tail.consistent(&last.tail)
            && last.patrol.as_ref().is_none_or(|before| {
                self.patrol.as_ref().is_some_and(|after| {
                    before
                        .iter()
                        .all(|(k, v)| after.get(k).is_some_and(|a| a >= v))
                })
            })
            && self.stages.keys().all(|key| key.ends_with("_ms"))
            && (last.stages.is_empty() || self.stages.keys().eq(last.stages.keys()))
            && last.stages.iter().all(|(k, &v)| self.stages[k] >= v)
    }
}

#[derive(Default)]
pub(super) struct Scans {
    // The index of the next release also distinguishes the terminal snapshot.
    readings: Vec<(usize, Snapshot)>,
}

impl Scans {
    pub fn record(&mut self, index: usize, line: &str) -> Result<()> {
        let snapshot: Snapshot = serde_json::from_str(line)?;
        let zero = Snapshot::default();
        let last = self.readings.last();
        ensure!(
            last.is_none_or(|(i, _)| index > *i)
                && snapshot.consistent(last.map_or(&zero, |(_, s)| s)),
            "inconsistent search counters after {index} releases"
        );
        self.readings.push((index, snapshot));
        Ok(())
    }

    fn depth(&self, casts: &[Cast]) -> Option<Value> {
        let trials: Vec<_> = self
            .readings
            .iter()
            .filter_map(|(index, s)| Some((casts.get(*index)?, s.depth.as_ref()?)))
            .collect();
        if trials.is_empty() {
            return None;
        }
        let group = |raised| {
            let mut chosen = Vec::new();
            let mut adjusted = 0;
            for &(cast, trial) in &trials {
                if trial.raised == raised {
                    chosen.push(cast);
                    adjusted += usize::from(trial.later > 0);
                }
            }
            let mut profile = outcomes(&chosen);
            profile["adjusted_again"] = json!(adjusted);
            profile
        };
        Some(json!({"control":group(false),"raised":group(true)}))
    }

    pub fn profile(&self, casts: &[Cast]) -> Option<Value> {
        let (through, total) = self.readings.last()?;
        let elapsed = total.stages.values().sum::<u64>();
        let mut edge = Vec::new();
        let mut tail = Vec::new();
        let mut unchanged = Vec::new();
        let zero = Snapshot::default();
        let mut previous = &zero;
        let mut next = 0;
        for (index, reading) in &self.readings {
            let Some(cast) = casts.get(*index) else { break };
            if *index == next {
                match (
                    reading.edge.casts - previous.edge.casts,
                    reading.tail.casts - previous.tail.casts,
                ) {
                    (0, 0) => unchanged.push(cast),
                    (1, 0) => edge.push(cast),
                    (0, 1) => tail.push(cast),
                    _ => {}
                }
            }
            previous = reading;
            next = index + 1;
        }
        Some(json!({
            "snapshots": self.readings.len(),
            "releases_before_snapshot": through,
            "totals": total,
            "exposure_ms": elapsed,
            "frames_per_second": (elapsed > 0).then(|| 1000. * total.frames as f64 / elapsed as f64),
            "edge": outcomes(&edge),
            "tail": outcomes(&tail),
            "unchanged": outcomes(&unchanged),
            "depth": self.depth(casts),
            "unclassified": casts.len() - edge.len() - tail.len() - unchanged.len(),
        }))
    }
}

pub(super) fn outcomes(casts: &[&Cast]) -> Value {
    json!({
        "releases": casts.len(),
        "bites": casts.iter().filter_map(|c| c.hook()).count(),
        "catches": casts.iter().filter(|c| c.caught).count(),
        "no_bite": casts.iter().filter(|c| c.wait.as_ref().is_some_and(|w| !w.hooked)).count(),
        "aim_ms": stats(casts.iter().map(|c| c.aim)),
        // Include misses and exclude pending waits. Counting only bites
        // would make a technique with costly timeouts appear faster.
        "press_to_wait_end_ms": stats(casts.iter().filter_map(|c| Some(c.aim + c.wait.as_ref()?.elapsed))),
        "press_to_dip_ms": stats(casts.iter().filter_map(|c| Some(c.aim + c.dip()?))),
        "release_to_dip_ms": stats(casts.iter().filter_map(|c| c.dip())),
        "dip_to_bite_ms": stats(casts.iter().filter_map(|c| c.hook()?.checked_sub(c.dip()?))),
    })
}
