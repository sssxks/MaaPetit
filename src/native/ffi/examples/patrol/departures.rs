//! Replay a possible early exit without ever shortening a live wait.
//! Only completed waits can be classified. Compare the first three
//! uninterrupted absences against the eventual hook, including slow bites.
use super::{Cast, Center, Scene, field, stats};
use anyhow::{Context, Result, ensure};
use petit_game::Escape;
use serde_json::{Value, json};

pub(super) struct Probe {
    pub elapsed: u64,
    sequence: u8,
    detect_us: u64,
    fish: Vec<Center>,
}

impl Probe {
    pub fn parse(cast: &Cast, line: &str) -> Result<Self> {
        let elapsed: u64 = field(line, "probeMs=")?.parse()?;
        let detect_us = field(line, "detectUs=")?.parse()?;
        let sequence: u8 = field(line, "sequence=")?.parse()?;
        let last = cast.probes.last();
        ensure!(
            cast.wait.is_none()
                && cast.probes.len() < 6
                && cast.released.checked_add(elapsed).is_some()
                && elapsed >= 7500
                && cast.splash.as_ref().is_none_or(|s| s.elapsed <= elapsed)
                && last.is_none_or(|p| elapsed.saturating_sub(p.elapsed) >= 450)
                && (sequence == 1 || last.is_some_and(|p| sequence == p.sequence + 1)),
            "unexpected shadow probe at {} ms",
            cast.released
        );
        let scene: Scene =
            serde_json::from_str(&line[line.find('{').context("missing probe scene")?..])?;
        ensure!(
            scene
                .fish
                .iter()
                .all(|p| (0.0..1280.).contains(&p.cx) && (0.0..720.).contains(&p.cy)),
            "invalid probe position"
        );
        Ok(Self {
            elapsed,
            sequence,
            detect_us,
            fish: scene.fish,
        })
    }
}

fn candidate(cast: &Cast) -> Option<u64> {
    let rest = cast.wait.as_ref()?.rest.as_ref()?;
    let mut watch = Escape::default();
    for probe in &cast.probes {
        if probe.sequence == 1 {
            watch = Escape::default();
        }
        let nearby = probe
            .fish
            .iter()
            .any(|p| Escape::nearby([rest.cx, rest.cy], [p.cx, p.cy]));
        if watch.sample(nearby) {
            return Some(probe.elapsed);
        }
    }
    None
}

pub(super) fn profile(casts: &[Cast]) -> Option<Value> {
    let sampled: Vec<_> = casts.iter().filter(|c| !c.probes.is_empty()).collect();
    if sampled.is_empty() {
        return None;
    }
    let waits: Vec<_> = sampled
        .iter()
        .filter_map(|&c| Some((c, c.wait.as_ref()?)))
        .collect();
    let candidates: Vec<_> = waits
        .iter()
        .filter_map(|(c, w)| Some((c, w, candidate(c)?)))
        .collect();
    let mut after_dip = 0;
    let mut before_dip = 0;
    let mut empty = Vec::new();
    for (cast, wait, at) in &candidates {
        if !wait.hooked {
            empty.push(wait.elapsed - at);
        } else if cast.dip().is_some_and(|d| d <= *at) {
            after_dip += 1;
        } else {
            before_dip += 1;
        }
    }
    Some(json!({
        "sampled_casts":sampled.len(),
        "pending":sampled.len()-waits.len(),
        "hooked":waits.iter().filter(|(_,w)|w.hooked).count(),
        "missed":waits.iter().filter(|(_,w)|!w.hooked).count(),
        "at_least_three":waits.iter().filter(|(c,_)|c.probes.iter().any(|p|p.sequence>=3)).count(),
        "detect_us":stats(sampled.iter().flat_map(|c|c.probes.iter().map(|p|p.detect_us))),
        "candidates":candidates.len(),
        "would_interrupt_hook":before_dip+after_dip,
        "would_interrupt_without_observed_dip":before_dip,
        "misses_identified":empty.len(),
        "remaining_wait_ms":stats(empty.into_iter()),
    }))
}

#[cfg(test)]
mod tests {
    use crate::{parse, profile};

    const EMPTY: &str = r#"coastal=releaseMs=1000 aimMs=400 {"fish":[]}
coastal=probeMs=7700 sequence=1 detectUs=37000 {"fish":[]}
coastal=probeMs=8160 sequence=2 detectUs=44000 {"fish":[{"cx":20,"cy":30}]}
coastal=probeMs=8630 sequence=3 detectUs=32000 {"fish":[]}
coastal=firstDipMs=0 waitMs=26000 hooked=false floatX=640 floatY=225"#;

    #[test]
    fn gaps_nearby_shadows_and_late_bites_change_the_estimate() {
        let summary = |s: &str| profile(&parse(s).unwrap())["departures"].clone();
        let empty = summary(EMPTY);
        assert_eq!(empty["remaining_wait_ms"]["sum"], 17370);
        assert_eq!(empty["misses_identified"], 1);
        assert_eq!(empty["detect_us"]["sum"], 113000);
        let late = EMPTY.replace("false", "true");
        assert_eq!(summary(&late)["would_interrupt_without_observed_dip"], 1);
        let dipped = summary(&late.replace("firstDipMs=0", "firstDipMs=3000"));
        assert_eq!(dipped["would_interrupt_hook"], 1);
        assert_eq!(dipped["would_interrupt_without_observed_dip"], 0);
        let nearby = EMPTY.replace(r#""cx":20,"cy":30"#, r#""cx":825,"cy":225"#);
        assert_eq!(summary(&nearby)["candidates"], 0);
        let reset = EMPTY.replace("sequence=3", "sequence=1");
        assert_eq!(summary(&reset)["candidates"], 0);
        let partial = EMPTY.split_once("coastal=firstDipMs=").unwrap().0;
        let s = summary(partial);
        assert_eq!(s["pending"], 1);
        assert_eq!(s["misses_identified"], 0);
        assert_eq!(parse(partial).unwrap().casts[0].last_event(), 9630);
        for malformed in [
            EMPTY.replace("=8160", "=8120"),
            EMPTY.replace("sequence=3", "sequence=4"),
            EMPTY.replace("=26000", "=8100"),
        ] {
            assert!(parse(&malformed).is_err());
        }
    }
}
