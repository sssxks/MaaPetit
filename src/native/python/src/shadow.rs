//! Diagnostic text for the legacy patrol logger. Detector feedback lives in petit-game.
use petit_game::ShadowSensitivity as Tuning;
use pyo3::prelude::*;
use std::collections::BTreeMap;

#[derive(FromPyObject)]
struct Candidate {
    source: String,
}

#[derive(FromPyObject)]
struct ResultInfo {
    status: String,
    cancel_reason: Option<String>,
    target_source: Option<String>,
    rejected_sources: Vec<String>,
}

#[pyclass(subclass, module = "maapetit._native")]
pub(super) struct ShadowSensitivity(Tuning);

#[pymethods]
impl ShadowSensitivity {
    #[new]
    #[pyo3(signature=(*,global_scale=1.0))]
    fn new(global_scale: f64) -> Self {
        Self(Tuning::new(global_scale))
    }

    #[classattr]
    const MIN_SCALE: f64 = Tuning::MIN;
    #[classattr]
    const GOLD_MIN_SCALE: f64 = Tuning::GOLD_MIN;
    #[classattr]
    const MAX_SCALE: f64 = Tuning::MAX;

    #[getter]
    fn global_scale(&self) -> f64 {
        self.0.global()
    }

    fn _biases(&self) -> BTreeMap<String, f64> {
        self.0.biases().clone()
    }

    #[getter]
    fn hit_count(&self) -> u32 {
        self.0.hits()
    }

    #[getter]
    fn false_positive_count(&self) -> u32 {
        self.0.false_positives()
    }

    #[getter]
    fn verify_reject_streak(&self) -> u8 {
        self.0.streak()
    }

    fn branch_scale(&self, branch: &str) -> f64 {
        self.0.scale(branch)
    }

    fn _lighting_changed(&mut self) {
        self.0.lighting_changed()
    }

    #[pyo3(signature=(now,*,ocean_ratio,had_candidates))]
    fn record_patrol_tick(
        &mut self,
        now: f64,
        ocean_ratio: f64,
        had_candidates: bool,
    ) -> Option<String> {
        let before = self.0.global();
        let seconds = self.0.patrol(now, ocean_ratio, had_candidates)? as u64;
        Some(format!(
            "连续巡逻 {seconds}s 暂未发现鱼影（海面占比 {:.0}%），在线自适应微调识鱼灵敏度系数（{before:.2} -> {:.2}）。",
            ocean_ratio * 100.,
            self.0.global()
        ))
    }

    #[pyo3(signature=(*,verified,candidate,now))]
    fn record_verify_result(
        &mut self,
        verified: bool,
        candidate: Candidate,
        now: f64,
    ) -> Option<String> {
        let branch = &candidate.source;
        let before = self.0.scale(branch);
        self.0.verify(now, branch, verified);
        let after = self.0.scale(branch);
        ((after-before).abs()>=0.01).then(||format!(
            "连续 3 次换视角二次确认未命中（疑似水面反光），温和收紧 {branch} 分支阈值系数（{before:.2} -> {after:.2}）。"
        ))
    }

    #[pyo3(signature=(aim_res,*,candidate=None,now))]
    fn record_aim_outcome(
        &mut self,
        aim_res: ResultInfo,
        candidate: Option<Candidate>,
        now: f64,
    ) -> Option<String> {
        let mut notes = Vec::new();
        for rejected in aim_res.rejected_sources {
            let before = self.0.scale(&rejected);
            self.0.reject(&rejected);
            let after = self.0.scale(&rejected);
            if (after - before).abs() >= 0.01 {
                notes.push(format!("{rejected}({before:.2}->{after:.2})"));
            }
        }
        let branch = aim_res
            .target_source
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| candidate.as_ref().map(|f| f.source.as_str()))
            .unwrap_or("primary");
        match aim_res.status.as_str() {
            "hit_cast" => {
                self.0.hit(now, branch);
                (!notes.is_empty())
                    .then(|| format!("瞄准过程中剔除误检分支并自动收紧：{}。", notes.join(", ")))
            }
            "cancelled" if aim_res.cancel_reason.as_deref() == Some("on_target_miss") => {
                let before = self.0.scale(branch);
                self.0.missed_probe(branch);
                let after = self.0.scale(branch);
                ((after-before).abs()>=0.01).then(||format!(
                    "浮标覆盖目标但未亮实心环（确认非真鱼），在线收紧 {branch} 分支阈值系数（{before:.2} -> {after:.2}）。"
                ))
            }
            _ => None,
        }
    }
}
