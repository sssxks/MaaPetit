//! Summarize a single Android patrol recorded with "-e contacts yes".
//! Times are relative to the run's monotonic clock. Never extrapolate the
//! last catch of a partial log into an hourly rate.
mod clock;
mod departures;
mod landing;
mod search;
mod splash;
mod stages;

use landing::Sampling;
use search::Scans;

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

/// Preserve the signed vertical error of a single shadow. A ring can
/// obscure a fish during the zoom. Count those casts even without a dip.
enum Release {
    NoRing,
    Obscured,
    School,
    Single { dx: f64, dy: f64 },
}

impl Scene {
    fn release(&self) -> Release {
        let Some(r) = &self.reticle else {
            return Release::NoRing;
        };
        match self.fish.as_slice() {
            [] => Release::Obscured,
            [fish] => Release::Single {
                dx: r.cx - fish.cx,
                dy: r.cy - fish.cy,
            },
            _ => Release::School,
        }
    }
}

impl Release {
    fn distance(&self) -> Option<f64> {
        match self {
            Self::Single { dx, dy } => Some(dx.hypot(*dy)),
            _ => None,
        }
    }

    fn profile(casts: &[Cast]) -> Value {
        let group = |select: fn(&Self) -> bool| {
            search::outcomes(
                &casts
                    .iter()
                    .filter(|c| select(&c.release))
                    .collect::<Vec<_>>(),
            )
        };
        json!({
            "above": group(|r| matches!(r, Self::Single{dy, ..} if *dy <= -10.)),
            "level": group(|r| matches!(r, Self::Single{dy, ..} if dy.abs() < 10.)),
            "below": group(|r| matches!(r, Self::Single{dy, ..} if *dy >= 10.)),
            "obscured": group(|r| matches!(r, Self::Obscured)),
            "school": group(|r| matches!(r, Self::School)),
            "no_ring": group(|r| matches!(r, Self::NoRing)),
        })
    }
}

struct Cast {
    intent: Option<u64>,
    released: u64,
    aim: u64,
    release: Release,
    splash: Option<splash::Splash>,
    probes: Vec<departures::Probe>,
    wait: Option<Wait>,
    landed: Option<u64>,
    caught: bool,
    sampling: Option<Sampling>,
}

struct Wait {
    dip: i64,
    elapsed: u64,
    hooked: bool,
    rest: Option<Center>,
}

impl Cast {
    fn last_event(&self) -> u64 {
        self.landed.unwrap_or_else(|| {
            self.released
                + self
                    .wait
                    .as_ref()
                    .map(|w| w.elapsed)
                    .or_else(|| self.probes.last().map(|p| p.elapsed))
                    .or_else(|| self.splash.as_ref().map(|s| s.elapsed))
                    .unwrap_or_default()
        })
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

struct Patrol {
    casts: Vec<Cast>,
    end: Option<u64>,
    scans: Scans,
    trace: Option<Value>,
    cancelled: Vec<u64>,
    pending_intent: Option<u64>,
}

fn parse(text: &str) -> Result<Patrol> {
    let mut scans = Scans::default();
    let mut trace = None;
    let mut casts: Vec<Cast> = Vec::new();
    let mut end = None;
    let mut cancelled = Vec::new();
    let mut pending_intent = None;
    let mut intent_end = 0;
    for line in text
        .lines()
        .filter_map(|line| line.split_once("coastal=").map(|(_, event)| event))
    {
        // The trace writer and the scan profiler flush after runMs.
        if line.starts_with("scans=") || line == "scansUnavailable=true" {
            continue;
        }
        if line.starts_with("traceSamples=") {
            ensure!(trace.is_none(), "duplicate trace report");
            let metric = |key| -> Result<u64> { Ok(field(line, key)?.parse()?) };
            let samples = metric("traceSamples=")?;
            let copy = metric("copyUs=")?;
            trace = Some(json!({
                "samples": samples, "copy_us": copy, "peak_us": metric("peakUs=")?,
                "mean_copy_us": (samples > 0).then(|| copy as f64 / samples as f64),
                "saved": metric("saved=")?, "skipped": metric("skipped=")?,
                "failed": metric("failed=")?, "bytes_written": metric("bytes=")?,
                "write_ms": metric("writeMs=")?, "cpu_ms": metric("cpuMs=")?,
            }));
            continue;
        }
        ensure!(end.is_none(), "unexpected event after run end");
        if let Some(search) = line.strip_prefix("search=") {
            scans.record(casts.len(), search)?;
        } else if let Some(ms) = line.strip_prefix("intentMs=") {
            let at = ms.parse()?;
            ensure!(
                pending_intent.is_none()
                    && at >= intent_end
                    && casts.last().is_none_or(|c| c.last_event() <= at),
                "out-of-order cast intent"
            );
            pending_intent = Some(at);
        } else if let Some(ms) = line.strip_prefix("cancelIntentMs=") {
            let start = pending_intent
                .take()
                .context("cancellation without intent")?;
            intent_end = ms.parse()?;
            cancelled.push(
                intent_end
                    .checked_sub(start)
                    .context("cancellation before intent")?,
            );
        } else if let Some(ms) = line.strip_prefix("runMs=") {
            end = Some(ms.parse()?);
            ensure!(
                end >= pending_intent && end >= Some(intent_end),
                "intent past run end"
            );
        } else if line.starts_with("releaseMs=") {
            let released: u64 = field(line, "releaseMs=")?.parse()?;
            let aim = field(line, "aimMs=")?.parse()?;
            ensure!(
                released >= aim
                    && pending_intent.is_none_or(|at| at <= released - aim)
                    && intent_end <= released - aim
                    && casts
                        .last()
                        .is_none_or(|c| c.last_event() <= released - aim),
                "expected one chronological patrol per file"
            );
            let scene: Scene =
                serde_json::from_str(&line[line.find('{').context("missing scene")?..])?;
            casts.push(Cast {
                intent: pending_intent.take(),
                released,
                aim,
                release: scene.release(),
                splash: None,
                probes: Vec::new(),
                wait: None,
                landed: None,
                caught: false,
                sampling: None,
            });
        } else if let Some(cast) = casts.last_mut() {
            if line.starts_with("splashMs=") {
                let splash = splash::Splash::parse(line)?;
                ensure!(
                    cast.splash.is_none()
                        && cast.probes.is_empty()
                        && cast.wait.is_none()
                        && cast.released.checked_add(splash.elapsed).is_some(),
                    "unexpected splash"
                );
                cast.splash = Some(splash);
            } else if line.starts_with("probeMs=") {
                let probe = departures::Probe::parse(cast, line)?;
                cast.probes.push(probe);
            } else if line.starts_with("firstDipMs=") {
                let dip = field(line, "firstDipMs=")?.parse()?;
                let elapsed = field(line, "waitMs=")?.parse()?;
                let hooked = field(line, "hooked=")?.parse()?;
                ensure!(
                    cast.wait.is_none()
                        && cast.released.checked_add(elapsed).is_some()
                        && cast.splash.as_ref().is_none_or(|s| s.elapsed <= elapsed)
                        && cast.probes.last().is_none_or(|p| p.elapsed <= elapsed)
                        && dip >= -1
                        && (dip <= 0 || dip as u64 <= elapsed),
                    "inconsistent wait at {} ms",
                    cast.released
                );
                let rest = splash::resting_position(line, dip)?;
                ensure!(
                    cast.probes.is_empty() || rest.is_some(),
                    "missing reference for shadow probes"
                );
                cast.wait = Some(Wait {
                    dip,
                    elapsed,
                    hooked,
                    rest,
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
    Ok(Patrol {
        casts,
        end,
        scans,
        trace,
        cancelled,
        pending_intent,
    })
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

fn profile(patrol: &Patrol) -> Value {
    let casts = patrol.casts.as_slice();
    let end = patrol.end;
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
                .filter(|c| c.release.distance().is_some_and(|d| (d < 20.) == near))
                .filter_map(Cast::dip),
        )
    };
    json!({
        "run_ms": end, "catches_per_hour": rate, "catches": catches, "releases": casts.len(),
        "intents": {
            "released": casts.iter().filter(|c| c.intent.is_some()).count(),
            "cancelled": patrol.cancelled.len(),
            "pending": patrol.pending_intent.is_some(),
        },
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
        "search": patrol.scans.profile(casts),
        "trace": patrol.trace,
        "release": Release::profile(casts),
        "splash": splash::profile(casts),
        "departures": departures::profile(casts),
        "ms": {
            "previous_evidence_to_press": stats(casts.windows(2).filter_map(|p|
                (p[1].released - p[1].aim).checked_sub(p[0].landed?))),
            "aim": stats(casts.iter().map(|c| c.aim)),
            "intent_to_press": stats(casts.iter().filter_map(|c| Some(c.released - c.aim - c.intent?))),
            "intent_to_release": stats(casts.iter().filter_map(|c| Some(c.released - c.intent?))),
            "intent_to_dip": stats(casts.iter().filter_map(|c| Some(c.released - c.intent? + c.dip()?))),
            "intent_to_bite": stats(casts.iter().filter_map(|c| Some(c.released - c.intent? + c.hook()?))),
            "intent_to_cancel": stats(patrol.cancelled.iter().copied()),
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
    let text = std::fs::read_to_string(path)?;
    if text.trim_start().starts_with('{') {
        println!("{}", serde_json::to_string_pretty(&stages::report(&text)?)?);
        return Ok(());
    }
    let patrol = parse(&text)?;
    ensure!(
        !patrol.casts.is_empty() || patrol.end.is_some(),
        "no contact records, run with -e contacts yes"
    );
    println!("{}", serde_json::to_string_pretty(&profile(&patrol))?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_out_of_band_scan_flush_but_reject_another_run() {
        let log = "coastal=runMs=500\ncoastal=scans=12 retained=12 cache/coastal-scans.jsonl";
        assert_eq!(parse(log).unwrap().end, Some(500));
        assert!(parse(&format!("{log}\ncoastal=runMs=600")).is_err());
    }

    #[test]
    fn distinguish_intent_from_press_and_keep_cancelled_and_missing_contacts() {
        let log = r#"coastal=intentMs=100
coastal=cancelIntentMs=260
coastal=intentMs=400
coastal=releaseMs=1200 aimMs=600 {"fish":[]}
coastal=firstDipMs=2000 waitMs=3500 hooked=true
coastal=intentMs=6000
coastal=releaseMs=6700 aimMs=500 {"fish":[]}
coastal=firstDipMs=-1 waitMs=18000 hooked=false
coastal=intentMs=25000"#;
        let p = profile(&parse(log).unwrap());
        assert_eq!(
            p["intents"],
            json!({"released":2,"cancelled":1,"pending":true})
        );
        let ms = &p["ms"];
        assert_eq!(ms["intent_to_press"]["mean"], 200);
        assert_eq!(ms["intent_to_cancel"]["mean"], 160);
        assert_eq!(ms["intent_to_dip"]["n"], 1);
        assert_eq!(ms["intent_to_dip"]["mean"], 2800);
        assert_eq!(ms["intent_to_bite"]["mean"], 4300);
        assert!(parse(&log.replace("intentMs=400", "intentMs=601")).is_err());
        assert!(parse(&format!("{log}\ncoastal=runMs=24999")).is_err());
    }

    #[test]
    fn release_height_keeps_misses_and_separates_obscured_and_unfinished_casts() {
        let log = r#"coastal=releaseMs=500 aimMs=200 {"fish":[{"cx":500,"cy":280}],"reticle":{"cx":500,"cy":290}}
coastal=firstDipMs=-1 waitMs=26000 hooked=false
coastal=releaseMs=27000 aimMs=400 {"fish":[],"reticle":{"cx":500,"cy":290}}
coastal=firstDipMs=2400 waitMs=3700 hooked=true
coastal=releaseMs=32500 aimMs=490 {"fish":[{"cx":500,"cy":300}],"reticle":{"cx":500,"cy":290}}
"#;
        let p = profile(&parse(log).unwrap());
        let r = &p["release"];
        assert_eq!(r["below"]["no_bite"], 1);
        assert_eq!(r["below"]["press_to_wait_end_ms"]["sum"], 26200);
        assert_eq!(r["below"]["press_to_dip_ms"]["n"], 0);
        assert_eq!(r["obscured"]["press_to_dip_ms"]["sum"], 2800);
        assert_eq!(r["above"]["releases"], 1);
        assert_eq!(r["above"]["press_to_wait_end_ms"]["n"], 0);
        assert_eq!(r["level"]["releases"], 0);
    }

    #[test]
    fn a_trial_includes_its_missed_wait_once_and_skips_unassigned_casts() {
        let trial = r#"coastal=search={"frames":1,"with_shadows":0,"walk_ms":100,"edge":{"casts":0,"extra_ms":0,"paired":0,"from_px":0,"to_px":0},"tail":{"casts":0,"extra_ms":0,"paired":0,"from_px":0,"to_px":0},"depth":{"raised":true,"x":3,"y":-14,"prior":false,"later":1}}"#;
        let log = format!(
            r#"coastal=releaseMs=1000 aimMs=400 {{"fish":[]}}
coastal=firstDipMs=1200 waitMs=3200 hooked=true
{trial}
coastal=releaseMs=5200 aimMs=550 {{"fish":[]}}
coastal=firstDipMs=-1 waitMs=26123 hooked=false
{trial}"#
        );
        let p = profile(&parse(&log).unwrap());
        let d = &p["search"]["depth"];
        assert_eq!(d["control"]["releases"], 0);
        assert_eq!(d["raised"]["releases"], 1);
        assert_eq!(d["raised"]["adjusted_again"], 1);
        assert_eq!(d["raised"]["press_to_wait_end_ms"]["sum"], 26673);
        assert_eq!(d["raised"]["press_to_dip_ms"]["n"], 0);
    }

    #[test]
    fn a_dropped_search_snapshot_does_not_shift_an_adjustment_onto_another_cast() {
        let log = r#"coastal=search={"frames":2,"with_shadows":1,"walk_ms":50,"track_ms":50,"edge":{"casts":1,"extra_ms":100,"paired":1,"from_px":38,"to_px":4},"tail":{"casts":0,"extra_ms":0,"paired":0,"from_px":0,"to_px":0}}
coastal=releaseMs=1000 aimMs=600 {"fish":[]}
coastal=firstDipMs=400 waitMs=540 hooked=true
coastal=1600ms EVIDENCE 沙丁鱼
coastal=releaseMs=3100 aimMs=600 {"fish":[]}
coastal=firstDipMs=0 waitMs=600 hooked=false
coastal=search={"frames":4,"with_shadows":3,"walk_ms":60,"track_ms":120,"edge":{"casts":1,"extra_ms":100,"paired":1,"from_px":38,"to_px":4},"tail":{"casts":1,"extra_ms":150,"paired":0,"from_px":0,"to_px":0}}
coastal=releaseMs=5200 aimMs=300 {"fish":[]}
coastal=search={"frames":5,"with_shadows":3,"walk_ms":130,"track_ms":120,"edge":{"casts":1,"extra_ms":100,"paired":1,"from_px":38,"to_px":4},"tail":{"casts":1,"extra_ms":150,"paired":0,"from_px":0,"to_px":0}}
coastal=runMs=8000
coastal=traceSamples=4 started=12345678 copyUs=1010 peakUs=310 saved=2 skipped=0 failed=0 bytes=43210 writeMs=50 cpuMs=45"#;
        let summary = profile(&parse(log).unwrap());
        assert_eq!(summary["trace"]["mean_copy_us"], 252.5);
        assert_eq!(summary["trace"]["bytes_written"], 43210);
        let searches = &summary["search"];
        assert_eq!(searches["frames_per_second"], 20.);
        assert_eq!(searches["edge"]["press_to_dip_ms"]["sum"], 1000);
        assert_eq!(searches["edge"]["catches"], 1);
        assert_eq!(searches["totals"]["tail"]["casts"], 1);
        assert_eq!(searches["tail"]["releases"], 0);
        assert_eq!(searches["unclassified"], 2);
        assert!(parse(&log.replace(r#""walk_ms":130"#, r#""walk_ms":59"#)).is_err());
    }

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
        let casts = parse(&log).unwrap().casts;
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
        let result = profile(&parse(log).unwrap());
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
        let result = profile(&parse(log).unwrap());
        assert!(result["catches_per_hour"].is_null());
        assert_eq!(result["blocks"][0]["releases"], 1);
        assert_eq!(result["blocks"][0]["first_dips"], 1);
        assert_eq!(result["blocks"][1]["first_dips"], 0);
        assert_eq!(result["blocks"][1]["unlocated"], 1);
        assert_eq!(result["blocks"][1]["no_dip"], 0);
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
