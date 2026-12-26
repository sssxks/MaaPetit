//! Summarize a single Android patrol recorded with "-e contacts yes".
//! Times are relative to the run's monotonic clock. Never extrapolate the
//! last catch of a partial log into an hourly rate.
mod clock;
mod landing;

use landing::Sampling;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Center {
    cx: f64,
    cy: f64,
}

#[derive(Deserialize)]
struct Scene {
    fish: Vec<Center>,
    reticle: Option<Center>,
}

struct Cast {
    released: u64,
    aim: u64,
    distance: Option<f64>,
    wait: Option<Wait>,
    landed: Option<u64>,
    caught: bool,
    sampling: Option<Sampling>,
}

struct Wait {
    dip: i64,
    elapsed: u64,
    hooked: bool,
}

impl Cast {
    fn last_event(&self) -> u64 {
        self.landed
            .unwrap_or_else(|| self.released + self.wait.as_ref().map_or(0, |w| w.elapsed))
    }

    fn dip(&self) -> Option<u64> {
        u64::try_from(self.wait.as_ref()?.dip)
            .ok()
            .filter(|&d| d > 0)
    }

    fn hook(&self) -> Option<u64> {
        let wait = self.wait.as_ref()?;
        wait.hooked.then_some(wait.elapsed)
    }
}

fn field<'a>(line: &'a str, key: &str) -> Result<&'a str> {
    line.split_whitespace()
        .find_map(|word| word.strip_prefix(key))
        .with_context(|| format!("missing {key} in {line}"))
}

fn parse(text: &str) -> Result<(Vec<Cast>, Option<u64>)> {
    let mut casts: Vec<Cast> = Vec::new();
    let mut end = None;
    for line in text
        .lines()
        .filter_map(|line| line.split_once("coastal=").map(|(_, event)| event))
    {
        ensure!(end.is_none(), "unexpected event after run end");
        if let Some(ms) = line.strip_prefix("runMs=") {
            end = Some(ms.parse()?);
        } else if line.starts_with("releaseMs=") {
            let released: u64 = field(line, "releaseMs=")?.parse()?;
            let aim = field(line, "aimMs=")?.parse()?;
            ensure!(
                released >= aim
                    && casts
                        .last()
                        .is_none_or(|c| c.last_event() <= released - aim),
                "expected one chronological patrol per file"
            );
            let scene: Scene =
                serde_json::from_str(&line[line.find('{').context("missing scene")?..])?;
            // No identity association is possible for a school from just the release frame.
            let distance = match (scene.reticle, scene.fish.as_slice()) {
                (Some(r), [f]) => Some((r.cx - f.cx).hypot(r.cy - f.cy)),
                _ => None,
            };
            casts.push(Cast {
                released,
                aim,
                distance,
                wait: None,
                landed: None,
                caught: false,
                sampling: None,
            });
        } else if let Some(cast) = casts.last_mut() {
            if line.starts_with("firstDipMs=") {
                let dip = field(line, "firstDipMs=")?.parse()?;
                let elapsed = field(line, "waitMs=")?.parse()?;
                let hooked = field(line, "hooked=")?.parse()?;
                ensure!(
                    cast.wait.is_none()
                        && cast.released.checked_add(elapsed).is_some()
                        && dip >= -1
                        && (dip <= 0 || dip as u64 <= elapsed),
                    "inconsistent wait at {} ms",
                    cast.released
                );
                cast.wait = Some(Wait {
                    dip,
                    elapsed,
                    hooked,
                });
            } else if line.starts_with("sampleUs=") {
                ensure!(
                    cast.sampling.is_none() && cast.landed.is_none(),
                    "duplicate evidence sampling"
                );
                cast.sampling = Some(Sampling::parse(line)?);
            } else if let Some((time, name)) = line.split_once("ms EVIDENCE ") {
                let landed = time.parse()?;
                ensure!(
                    cast.landed.is_none()
                        && landed >= cast.released + cast.hook().context("landing without bite")?,
                    "landing before bite"
                );
                cast.landed = Some(landed);
                cast.caught = !matches!(name.trim(), "" | "null");
            }
        }
    }
    if let (Some(end), Some(last)) = (end, casts.last()) {
        ensure!(
            end >= last.last_event(),
            "run ends before the last observation"
        );
    }
    Ok((casts, end))
}

fn stats(values: impl Iterator<Item = u64>) -> Value {
    let mut v: Vec<_> = values.collect();
    v.sort_unstable();
    let n = v.len();
    if n == 0 {
        return json!({"n": 0});
    }
    let sum = v.iter().sum::<u64>();
    let median = v[(n - 1) / 2].midpoint(v[n / 2]);
    json!({"n": n, "sum": sum, "mean": sum / n as u64, "p50": median, "p90": v[(9*n).div_ceil(10)-1]})
}

fn profile(casts: &[Cast], end: Option<u64>) -> Value {
    let landings = || casts.iter().filter(|c| c.caught).filter_map(|c| c.landed);
    let catches = landings().count();
    let rate = end
        .filter(|&ms| ms > 0)
        .map(|ms| 3_600_000.0 * catches as f64 / ms as f64);
    let observed = end
        .or_else(|| casts.last().map(Cast::last_event))
        .unwrap_or_default();
    let dips = |near| {
        stats(
            casts
                .iter()
                .filter(|c| c.distance.is_some_and(|d| (d < 20.) == near))
                .filter_map(Cast::dip),
        )
    };
    json!({
        "run_ms": end, "catches_per_hour": rate, "catches": catches, "releases": casts.len(),
        "bites": casts.iter().filter_map(Cast::hook).count(),
        "pending_wait": casts.iter().filter(|c| c.wait.is_none()).count(),
        "unconfirmed": casts.iter().filter(|c| c.landed.is_some() && !c.caught).count(),
        "no_bite": casts.iter().filter(|c| c.wait.as_ref().is_some_and(|w| !w.hooked)).count(),
        "unlocated": casts.iter().filter(|c| c.wait.as_ref().is_some_and(|w| w.dip == -1)).count(),
        "no_dip": casts.iter().filter(|c| c.wait.as_ref().is_some_and(|w| w.dip == 0)).count(),
        "pending_landing": casts.iter().filter(|c| c.hook().is_some() && c.landed.is_none()).count(),
        "rolling_hour": clock::rolling_hour(casts, observed),
        "blocks": clock::blocks(casts, observed),
        "evidence": Sampling::profile(casts),
        "ms": {
            "previous_evidence_to_press": stats(casts.windows(2).filter_map(|p|
                (p[1].released - p[1].aim).checked_sub(p[0].landed?))),
            "aim": stats(casts.iter().map(|c| c.aim)),
            "press_to_dip": stats(casts.iter().filter_map(|c| Some(c.aim + c.dip()?))),
            "release_to_dip": stats(casts.iter().filter_map(Cast::dip)),
            "single_under_20px_to_dip": dips(true),
            "single_at_least_20px_to_dip": dips(false),
            "dip_to_bite": stats(casts.iter().filter_map(|c| c.hook()?.checked_sub(c.dip()?))),
            "release_to_bite": stats(casts.iter().filter_map(Cast::hook)),
            "bite_to_evidence": stats(casts.iter().filter_map(|c| Some(c.landed? - c.released - c.hook()?))),
            "sampling_within_landing": stats(casts.iter().filter_map(|c| Some(c.sampling.as_ref()?.sample_us / 1000))),
        }
    })
}

fn main() -> Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .context("expected a patrol log")?;
    let (casts, end) = parse(&std::fs::read_to_string(path)?)?;
    ensure!(
        !casts.is_empty() || end.is_some(),
        "no contact records, run with -e contacts yes"
    );
    println!("{}", serde_json::to_string_pretty(&profile(&casts, end))?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_counts_drop_expired_fish_and_resolve_simultaneous_events_once() {
        let mut log = String::new();
        for (time, name) in [
            (10, "a"),
            (100, "b"),
            (3600000, "c"),
            (3600010, "d"),
            (3600150, "null"),
        ] {
            log.push_str(&format!(
                r#"coastal=releaseMs={} aimMs=1 {{"fish":[]}}
coastal=firstDipMs=1 waitMs=2 hooked=true
coastal={time}ms EVIDENCE {name}
"#,
                time - 4
            ));
        }
        let (casts, _) = parse(&log).unwrap();
        assert!(clock::rolling_hour(&casts, 3599999).is_none());
        let hour = clock::rolling_hour(&casts, 3600150).unwrap();
        assert_eq!(hour["first"], 3);
        assert_eq!(hour["last"], 2);
        assert_eq!(hour["min"], 2);
        assert_eq!(hour["max"], 3);
    }

    #[test]
    fn keep_retraction_out_of_search_and_avoid_double_counting_partial_waits() {
        let log = r#"coastal=releaseMs=590000 aimMs=500 {"fish":[]}
coastal=firstDipMs=0 waitMs=26000 hooked=false
coastal=releaseMs=640000 aimMs=1000 {"fish":[]}
coastal=firstDipMs=2000 waitMs=3000 hooked=true
coastal=runMs=644000"#;
        let (casts, end) = parse(log).unwrap();
        let result = profile(&casts, end);
        let blocks = &result["blocks"];
        assert_eq!(blocks[0]["wait_ms"], 10000);
        assert_eq!(blocks[1]["wait_ms"], 19000);
        assert_eq!(blocks[1]["after_miss_ms"], 23000);
        assert_eq!(blocks[1]["between_ms"], 0);
        assert_eq!(blocks[1]["unattributed_ms"], 1000);
        assert_eq!(result["pending_landing"], 1);
        assert!(parse(&format!("{log}\n{log}")).is_err());
    }

    #[test]
    fn a_cast_can_cross_a_block_boundary_and_a_failed_wait_is_not_a_bite() {
        let log = r#"coastal=releaseMs=598000 aimMs=500 flags=176 {"fish":[],"reticle":null}
coastal=firstDipMs=2000 waitMs=5000 hooked=true
coastal=sampleUs=631756 saveUs=21 readerUs=55 ocrUs=54023 rows=3
coastal=607000ms EVIDENCE 鳀鱼
coastal=releaseMs=609000 aimMs=600 flags=176 {"fish":[],"reticle":null}
coastal=firstDipMs=-1 waitMs=22000 hooked=false"#;
        let (casts, end) = parse(log).unwrap();
        let result = profile(&casts, end);
        assert!(result["catches_per_hour"].is_null());
        assert_eq!(result["blocks"][0]["releases"], 1);
        assert_eq!(result["blocks"][1]["catches"], 1);
        assert_eq!(result["blocks"][1]["between_ms"], 1400);
        assert_eq!(result["blocks"][1]["observed_ms"], 31000);
        assert_eq!(result["no_bite"], 1);
        assert_eq!(result["ms"]["previous_evidence_to_press"]["mean"], 1400);
        assert_eq!(result["ms"]["press_to_dip"]["p50"], 2500);
        assert_eq!(result["ms"]["dip_to_bite"]["p90"], 3000);
        assert_eq!(result["ms"]["bite_to_evidence"]["sum"], 4000);
        assert_eq!(result["evidence"]["sampling_us"]["p50"], 631756);
        assert_eq!(result["evidence"]["ocr_us"]["sum"], 54023);
        assert_eq!(result["evidence"]["rows"]["mean"], 3);
    }
}
