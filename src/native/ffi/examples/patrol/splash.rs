//! Match the same set of unambiguous casts at release and near splashdown.
//! A fish can swim away during flight even when the ring was centered.
use super::{Cast, Center, Scene, field, stats};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub(super) struct Splash {
    pub elapsed: u64,
    detect_us: u64,
    heading: Option<f64>,
    fish: Vec<Center>,
}

impl Splash {
    pub fn parse(line: &str) -> Result<Self> {
        let elapsed = field(line, "splashMs=")?.parse()?;
        let detect_us = field(line, "detectUs=")?.parse()?;
        let heading = if line.contains(" heading=") {
            match field(line, "heading=")? {
                "256" => Some(-1.),
                "512" => Some(1.),
                "0" => None,
                _ => anyhow::bail!("invalid splash direction"),
            }
        } else {
            None
        };
        let scene: Scene =
            serde_json::from_str(&line[line.find('{').context("missing splash scene")?..])?;
        Ok(Self {
            elapsed,
            detect_us,
            heading,
            fish: scene.fish,
        })
    }
}

pub(super) fn resting_position(line: &str, dip: i64) -> Result<Option<Center>> {
    if !line.contains("floatX=") && !line.contains("floatY=") {
        return Ok(None);
    }
    let cx = field(line, "floatX=")?.parse()?;
    let cy = field(line, "floatY=")?.parse()?;
    ensure!(
        dip >= 0 && (0.0..1280.).contains(&cx) && (0.0..720.).contains(&cy),
        "inconsistent bobber position"
    );
    Ok(Some(Center { cx, cy }))
}

struct Pair<'a> {
    cast: &'a Cast,
    before: f64,
    after: f64,
    lead: Option<f64>,
    dy: f64,
}

impl<'a> Pair<'a> {
    fn new(cast: &'a Cast) -> Option<Self> {
        let before = cast.release.distance()?;
        let splash = cast.splash.as_ref()?;
        let [fish] = splash.fish.as_slice() else {
            return None;
        };
        let float = cast.wait.as_ref()?.rest.as_ref()?;
        let after = (fish.cx - float.cx).hypot(fish.cy - float.cy);
        Some(Self {
            cast,
            before,
            after,
            lead: splash.heading.map(|sign| sign * (float.cx - fish.cx)),
            dy: float.cy - fish.cy,
        })
    }
}

fn outcomes<'a>(group: impl Iterator<Item = &'a Pair<'a>>) -> Value {
    super::search::outcomes(&group.map(|p| p.cast).collect::<Vec<_>>())
}

pub(super) fn profile(casts: &[Cast]) -> Option<Value> {
    let samples = || casts.iter().filter_map(|c| c.splash.as_ref());
    let n = samples().count();
    if n == 0 {
        return None;
    }
    let pairs: Vec<_> = casts.iter().filter_map(Pair::new).collect();
    Some(json!({
        "samples": n,
        "no_shadow": samples().filter(|s| s.fish.is_empty()).count(),
        "multiple": samples().filter(|s| s.fish.len() > 1).count(),
        "elapsed_ms": stats(samples().map(|s| s.elapsed)),
        "detect_us": stats(samples().map(|s| s.detect_us)),
        "paired": pairs.len(),
        "horizontal": {
            "behind": outcomes(pairs.iter().filter(|p| p.lead.is_some_and(|d| d < -10.))),
            "centered": outcomes(pairs.iter().filter(|p| p.lead.is_some_and(|d| d.abs() <= 10.))),
            "ahead": outcomes(pairs.iter().filter(|p| p.lead.is_some_and(|d| d > 10.))),
            "unknown": pairs.iter().filter(|p| p.lead.is_none()).count(),
        },
        "vertical": {
            "above": outcomes(pairs.iter().filter(|p| p.dy < -20.)),
            "level": outcomes(pairs.iter().filter(|p| p.dy.abs() <= 20.)),
            "below": outcomes(pairs.iter().filter(|p| p.dy > 20.)),
        },
        "release": {
            "under_20": outcomes(pairs.iter().filter(|p| p.before < 20.)),
            "at_least_20": outcomes(pairs.iter().filter(|p| p.before >= 20.)),
        },
        "splash": {
            "under_20": outcomes(pairs.iter().filter(|p| p.after < 20.)),
            "20_to_40": outcomes(pairs.iter().filter(|p| (20.0..40.0).contains(&p.after))),
            "at_least_40": outcomes(pairs.iter().filter(|p| p.after >= 40.)),
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn pairing_excludes_schools_and_keeps_no_bite_separate_from_missing_dips() {
        let log = r#"coastal=releaseMs=500 aimMs=300 {"fish":[{"cx":500,"cy":200}],"reticle":{"cx":505,"cy":200}}
coastal=splashMs=715 detectUs=11000 heading=256 {"fish":[{"cx":480,"cy":218}]}
coastal=firstDipMs=0 waitMs=26000 hooked=false floatX=520 floatY=218
coastal=releaseMs=28000 aimMs=400 {"fish":[{"cx":250,"cy":284}],"reticle":{"cx":230,"cy":280}}
coastal=splashMs=765 detectUs=14000 heading=512 {"fish":[{"cx":235,"cy":285}]}
coastal=firstDipMs=2100 waitMs=5200 hooked=true floatX=235 floatY=280
coastal=36000ms EVIDENCE 银鲳
coastal=releaseMs=37800 aimMs=500 {"fish":[{"cx":250,"cy":284}],"reticle":{"cx":230,"cy":280}}
coastal=splashMs=720 detectUs=12000 {"fish":[{"cx":235,"cy":285},{"cx":85,"cy":87}]}
coastal=firstDipMs=2200 waitMs=5000 hooked=true floatX=235 floatY=280"#;
        let partial = log.split_once("coastal=firstDipMs").unwrap().0;
        let summary = crate::profile(&parse(partial).unwrap());
        assert_eq!(summary["pending_wait"], 1);
        assert_eq!(summary["blocks"][0]["wait_ms"], 715);
        assert_eq!(summary["splash"]["paired"], 0);
        let p = profile(&parse(log).unwrap().casts).unwrap();
        assert_eq!(p["samples"], 3);
        assert_eq!(p["paired"], 2);
        assert_eq!(p["multiple"], 1);
        assert_eq!(p["horizontal"]["behind"]["no_bite"], 1);
        assert_eq!(p["horizontal"]["centered"]["catches"], 1);
        assert_eq!(p["vertical"]["level"]["releases"], 2);
        let legacy = parse(&log.replace(" heading=256", "")).unwrap();
        assert_eq!(profile(&legacy.casts).unwrap()["horizontal"]["unknown"], 1);
        assert_eq!(p["release"]["under_20"]["no_bite"], 1);
        let far = &p["splash"]["at_least_40"];
        assert_eq!(far["no_bite"], 1);
        assert_eq!(far["release_to_dip_ms"]["n"], 0);
        let near = &p["splash"]["under_20"];
        assert_eq!(near["press_to_dip_ms"]["p50"], 2500);
        assert_eq!(near["dip_to_bite_ms"]["n"], 1);
        assert_eq!(near["catches"], 1);
        assert!(parse(&log.replace("waitMs=26000", "waitMs=600")).is_err());
        assert!(parse(&log.replace("floatX=520", "floatX=NaN")).is_err());
    }
}
