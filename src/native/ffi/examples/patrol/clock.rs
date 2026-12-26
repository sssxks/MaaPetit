//! Durations and catches share the run clock. Split each observed interval
//! where it crosses a block boundary, including the wait on an empty cast.
use super::Cast;
use serde_json::{Value, json};

const BLOCK: u64 = 600_000;
const HOUR: u64 = 6 * BLOCK;

struct Window {
    start: u64,
    end: u64,
}

impl Window {
    fn includes(&self, time: u64) -> bool {
        self.start < time && time <= self.end
    }

    fn duration(&self, from: u64, to: u64) -> u64 {
        self.end.min(to).saturating_sub(self.start.max(from))
    }

    fn summarize(&self, casts: &[Cast]) -> Value {
        let (mut between, mut after_miss, mut aiming, mut waiting, mut reeling) = (0, 0, 0, 0, 0);
        let (mut releases, mut catches) = (0, 0);
        let (mut dips, mut unlocated, mut no_dip) = (0, 0, 0);
        let mut previous = None;
        for cast in casts {
            let down = cast.released - cast.aim;
            match previous {
                Some((true, at)) => between += self.duration(at, down),
                Some((false, at)) => after_miss += self.duration(at, down),
                None => {}
            }
            aiming += self.duration(down, cast.released);
            releases += usize::from(self.includes(cast.released));
            previous = None;
            if let Some(wait) = &cast.wait {
                // Count contact coverage by release cohort, even when
                // the hook or the landing falls in the following block.
                if self.includes(cast.released) {
                    match wait.dip {
                        -1 => unlocated += 1,
                        0 => no_dip += 1,
                        _ => dips += 1,
                    }
                }
                let at = cast.released + wait.elapsed;
                waiting += self.duration(cast.released, at);
                if !wait.hooked {
                    previous = Some((false, at));
                } else if let Some(landed) = cast.landed {
                    reeling += self.duration(at, landed);
                    catches += usize::from(cast.caught && self.includes(landed));
                    previous = Some((true, landed));
                }
            } else if let Some(splash) = &cast.splash {
                waiting += self.duration(cast.released, cast.released + splash.elapsed);
            }
        }
        let elapsed = self.end - self.start;
        json!({
            "start_min": self.start / 60_000, "observed_ms": elapsed,
            "releases": releases, "catches": catches,
            "first_dips": dips, "unlocated": unlocated, "no_dip": no_dip,
            "between_ms": between, "after_miss_ms": after_miss, "aim_ms": aiming,
            "wait_ms": waiting, "bite_to_evidence_ms": reeling,
            "unattributed_ms": elapsed - between - after_miss - aiming - waiting - reeling,
        })
    }
}

pub(super) fn blocks(casts: &[Cast], observed: u64) -> Vec<Value> {
    (0..observed.div_ceil(BLOCK))
        .map(|index| {
            let start = index * BLOCK;
            Window {
                start,
                end: start.saturating_add(BLOCK).min(observed),
            }
            .summarize(casts)
        })
        .collect()
}

/// Exact count over (end - 1h, end]. Between successive entry and expiry
/// events the count is constant. Include both boundary windows even in a
/// partial log, once there is a full hour of observations.
pub(super) fn rolling_hour(casts: &[Cast], observed: u64) -> Option<Value> {
    if observed < HOUR {
        return None;
    }
    let landed: Vec<_> = casts
        .iter()
        .filter(|c| c.caught)
        .filter_map(|c| c.landed)
        .collect();
    let count =
        |end| landed.partition_point(|&t| t <= end) - landed.partition_point(|&t| t <= end - HOUR);
    let first = count(HOUR);
    let mut min = first;
    let mut max = first;
    for &at in &landed {
        for end in [at, at.saturating_add(HOUR)] {
            if (HOUR..=observed).contains(&end) {
                let catches = count(end);
                min = min.min(catches);
                max = max.max(catches);
            }
        }
    }
    Some(
        json!({"first": first, "last": count(observed), "min": min, "max": max,
        "observed_ms": observed}),
    )
}
