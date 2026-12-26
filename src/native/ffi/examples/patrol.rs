//! Summarize a single Android patrol recorded with "-e contacts yes".
//! Times are relative to the run's monotonic clock. Never extrapolate the
//! last catch of a partial log into an hourly rate.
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
    sampling: Option<u64>,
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
                    cast.wait.is_none() && dip >= -1 && (dip <= 0 || dip as u64 <= elapsed),
                    "inconsistent wait at {} ms",
                    cast.released
                );
                cast.wait = Some(Wait {
                    dip,
                    elapsed,
                    hooked,
                });
            } else if line.starts_with("sampleUs=") {
                cast.sampling = Some(field(line, "sampleUs=")?.parse::<u64>()? / 1000);
            } else if let Some((time, name)) = line.split_once("ms EVIDENCE ") {
                let landed = time.parse()?;
                ensure!(
                    landed >= cast.released + cast.hook().context("landing without bite")?,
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
    const BLOCK: u64 = 600_000;
    let observed = end
        .or_else(|| casts.last().map(Cast::last_event))
        .unwrap_or_default();
    let blocks: Vec<_> = (0..observed.div_ceil(BLOCK))
        .map(|b| {
            let start = b * BLOCK;
            let until = (start + BLOCK).min(observed);
            // Assign a catch exactly at the ten minute mark to the elapsed block.
            let in_block = |t| start < t && t <= until;
            let between: u64 = casts
                .windows(2)
                .filter_map(|p| {
                    let left = p[0].landed?.max(start);
                    let right = (p[1].released - p[1].aim).min(until);
                    Some(right.saturating_sub(left))
                })
                .sum();
            json!({
                "start_min": b * 10,
                "observed_ms": until - start,
                "between_ms": between,
                "releases": casts.iter().filter(|c| in_block(c.released)).count(),
                "catches": landings().filter(|&t| in_block(t)).count(),
            })
        })
        .collect();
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
        "blocks": blocks,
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
            "sampling_within_landing": stats(casts.iter().filter_map(|c| c.sampling)),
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
    fn a_cast_can_cross_a_block_boundary_and_a_failed_wait_is_not_a_bite() {
        let log = r#"coastal=releaseMs=598000 aimMs=500 flags=176 {"fish":[],"reticle":null}
coastal=firstDipMs=2000 waitMs=5000 hooked=true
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
    }
}
