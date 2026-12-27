use super::super::{claim::Screen, cv::Cv};
use super::{
    desktop::{Host, Result, Stop},
    model,
    runtime::{Image, Run},
    terrain::{snow, Filter},
    tracking::dist,
    Detection, Point,
};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::time::Duration;

const FAILED: &str = "赶海模型推理失败。";
#[derive(Default)]
pub(super) struct Scan {
    pub confidence: Option<f64>,
    pub locked: Option<Detection>,
    pub shift: Point,
    pub watch: Option<f64>,
    pub survey: bool,
    pub focus: Option<Point>,
}
impl<H: Host> Run<H> {
    pub fn snow(&self, f: &Image<H>, feet: f64) -> bool {
        let y = feet as usize;
        (285..=680).contains(&y)
            && [436, 739]
                .into_iter()
                .all(|x| snow(f.pixels(), x, y - 238, 105, 143) >= 0.62)
    }
    pub fn segment(&mut self, f: &Image<H>) -> Result {
        let mask = self
            .segmenter
            .segment(&self.cv, f.pixels(), false)
            .ok_or(FAILED)?;
        self.io.check()?;
        self.terrain.ground = Some(mask);
        Ok(())
    }
    pub fn coastal(&mut self, f: &Image<H>) -> Result<Option<Vec<u8>>> {
        let Some(net) = &mut self.coast else {
            self.terrain.ocean = None;
            return Ok(None);
        };
        let labels = net.segment(&self.cv, f.pixels(), true).ok_or(FAILED)?;
        self.terrain.ocean = Some(model::expand(&self.cv, &labels, 1));
        let pier = model::expand(&self.cv, &labels, 2);
        self.io.check()?;
        Ok(Some(pier))
    }
    pub fn clear_of_pier(&self, d: Detection, pier: Option<&[u8]>, level: bool) -> bool {
        let Some(p) = pier else { return true };
        if !p.iter().any(|&v| v > 0) {
            return true;
        }
        let (x, y) = d.center();
        let target = (x.round_ties_even() as i32, y.round_ties_even() as i32);
        self.cv
            .line_mask(
                (1280, 720),
                (640, if level { 540 } else { 420 }),
                target,
                44,
            )
            .is_some_and(|m| !m.iter().zip(p).any(|(&a, &b)| a > 0 && b > 0))
    }
    fn infer(&self, f: &Image<H>, center: Option<Point>, min: f64) -> Result<Vec<Detection>> {
        #[cfg(test)]
        if let Some(hits) = self.io.detections(f) {
            return Ok(hits);
        }
        let hits = self
            .detector
            .lock()
            .map_err(|_| FAILED)?
            .detect(&self.cv, f.pixels(), center, min)
            .ok_or(FAILED)?;
        self.io.check()?;
        Ok(hits)
    }
    // Only the immutable pixel slice crosses the thread boundary. The foreground
    // controller and the frame owner remain on this thread until the worker joins.
    fn watching(&mut self, f: &Image<H>, min: f64, until: f64) -> Result<Vec<Detection>> {
        #[cfg(test)]
        if let Some(hits) = self.io.detections(f) {
            return Ok(hits);
        }
        let detector = self.detector.clone();
        let pixels = f.pixels();
        std::thread::scope(|scope| {
            let (tx, rx) = sync_channel(1);
            scope.spawn(move || {
                let hits =
                    Cv::load().and_then(|cv| detector.lock().ok()?.detect(&cv, pixels, None, min));
                let _ = tx.send(hits);
            });
            loop {
                match rx.recv_timeout(Duration::from_millis(24)) {
                    Ok(hits) => return hits.ok_or(FAILED.into()),
                    Err(RecvTimeoutError::Disconnected) => return Err(FAILED.into()),
                    Err(RecvTimeoutError::Timeout) => {}
                }
                self.io.check()?;
                if self.now() >= until {
                    return rx.recv().ok().flatten().ok_or(FAILED.into());
                }
                let fresh = self.frame(false)?;
                if self.blocked(&fresh)? {
                    self.stop()?;
                    return Err(Stop::Lost);
                }
                let snow =
                    self.opts.contour && self.walk.forward > 0 && self.snow(&fresh, self.feet());
                if snow {
                    self.stop()?;
                }
                if self.now() < until && self.prompt(&fresh, false) {
                    // The prompt may expire before inference finishes. Fire on
                    // the task thread, then join before starting confirmation.
                    return match self.clamp(fresh, false)? {
                        Some(before) => {
                            self.last = Some(before);
                            Err(Stop::Prompt)
                        }
                        None => Err(Stop::Lost),
                    };
                }
                if snow {
                    return Err(Stop::Lost);
                }
            }
        })
    }
    pub fn survey_boxes(
        &mut self,
        f: &Image<H>,
        min: f64,
        focus: Option<Point>,
        probe_center: bool,
    ) -> Result<Vec<Detection>> {
        if self.opts.patrol_only {
            return self.infer(f, None, min);
        }
        let mut hits = self.infer(f, None, min.min(0.065))?;
        let hint = hits
            .iter()
            .filter(|d| d.species() == 5)
            .min_by(|a, b| b.score.total_cmp(&a.score))
            .map(|d| d.center());
        hits.retain(|d| d.score >= min);
        if hits.iter().any(|d| {
            (5..=10).contains(&d.id) && focus.is_none_or(|p| (d.center().0 - p.0).abs() <= 150.)
        }) {
            return Ok(hits);
        }
        let focus = focus.or(hint);
        if focus.is_none()
            && (!probe_center || self.now() < self.next_crop || hits.iter().any(|d| d.id <= 10))
        {
            return Ok(hits);
        }
        let center = focus.unwrap_or((640., 322.));
        let local = self.infer(f, Some(center), self.opts.confidence)?;
        if focus.is_none() {
            self.next_crop = self.now() + 0.50;
        }
        hits.extend(local.into_iter().filter(|d| {
            d.species() == 5
                && d.score >= self.opts.confidence
                && (focus.is_none() || dist(d.center(), center) <= 160.)
        }));
        Ok(hits)
    }
    pub fn filter(
        &mut self,
        f: &Image<H>,
        hits: &[Detection],
        acquire: bool,
        update_reefs: bool,
    ) -> Vec<Detection> {
        let config = Filter {
            now: self.now(),
            yaw: self.yaw,
            pitch: self.pitch,
            scale: self.io.scale(),
            min: acquire.then_some(self.opts.confidence),
            contour: self.opts.contour,
            patrol_only: self.opts.patrol_only,
            update_reefs,
        };
        self.terrain.filter(f.pixels(), hits, config)
    }
    pub fn crop(
        &mut self,
        f: &Image<H>,
        p: Point,
        confidence: Option<f64>,
    ) -> Result<Vec<Detection>> {
        let hits = self.infer(f, Some(p), confidence.unwrap_or(self.opts.confidence))?;
        Ok(self.filter(f, &hits, confidence.is_none(), false))
    }
    pub fn detect(&mut self, f: &Image<H>, s: Scan) -> Result<Vec<Detection>> {
        let min = s.confidence.unwrap_or(self.opts.confidence);
        let mut hits = if s.survey {
            self.survey_boxes(f, min, s.focus, !self.opts.continuous)?
        } else if let Some(until) = s.watch {
            self.watching(f, min, until)?
        } else {
            self.infer(f, None, min)?
        };
        self.io.check()?;
        if s.survey {
            if self.walk != super::motion::Walk::STOP
                && hits.iter().any(|d| {
                    d.id == 14 && d.rect[3] >= 420. && d.rect[0] < 980. && d.rect[2] > 300.
                })
            {
                self.stop()?;
            }
            if !hits.iter().any(|d| d.id <= 10) {
                return Ok(vec![]);
            }
            self.segment(f)?;
            let pier = self.coastal(f)?;
            hits.retain(|d| d.id > 10 || self.clear_of_pier(*d, pier.as_deref(), true));
        }
        if s.locked.is_some_and(|d| matches!(d.id, 1 | 2))
            && s.shift.0.hypot(s.shift.1) > 24.
            && hits
                .iter()
                .any(|d| matches!(d.id, 1 | 2) && self.terrain.deep(d.center()))
        {
            self.segment(f)?;
            self.coastal(f)?;
        }
        let mut filtered = self.filter(f, &hits, s.confidence.is_none(), true);
        if s.locked.is_some_and(|d| d.species() != 7) {
            let mut n = 0;
            for i in 0..filtered.len() {
                let mut d = filtered[i];
                if d.distant(self.io.scale()) {
                    if d.score < self.opts.confidence {
                        continue;
                    }
                    let local = self.infer(f, Some(d.center()), self.opts.confidence)?;
                    let Some(hit) = d.verified(&local) else {
                        self.trace("远处疑似螯龙虾局部复核未通过，不切换目标。");
                        continue;
                    };
                    d = hit;
                }
                filtered[n] = d;
                n += 1;
            }
            filtered.truncate(n);
        }
        Ok(filtered)
    }
}
