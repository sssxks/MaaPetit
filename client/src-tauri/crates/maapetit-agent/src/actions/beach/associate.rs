use super::super::{claim::Screen, cv::Cv};
use super::{
    desktop::{Host, Result},
    detect::Scan,
    pursuit::Pursuit,
    runtime::{Image, Run},
    species::Plan,
    tracking::{dist, project},
    Detection, Point,
};

pub(super) fn crop(p: &[u8], l: i32, t: i32, w: i32, h: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity((3 * w * h) as usize);
    for j in t..t + h {
        out.extend_from_slice(&p[((1280 * j + l) * 3) as usize..][..(3 * w) as usize]);
    }
    out
}
pub(super) fn crab_patch(
    cv: &Cv,
    previous: &[u8],
    current: &[u8],
    d: Detection,
    shift: Point,
) -> Option<Detection> {
    if std::ptr::eq(previous, current) || !matches!(d.id, 1 | 2) {
        return None;
    }
    let [x, y, r, b] = d.rect.map(|v| v.round_ties_even() as i32);
    let (w, h) = (r - x, b - y);
    if !(18..=112).contains(&w) || !(14..=96).contains(&h) || x < 0 || r > 1280 || y < 80 || b > 720
    {
        return None;
    }
    let patch = crop(previous, x, y, w, h);
    let gray = cv.gray(&patch, w as usize);
    let (mut sum, mut sq) = (0., 0.);
    for &v in &gray {
        sum += v as f64;
        sq += (v as f64).powi(2);
    }
    let n = gray.len() as f64;
    if sq / n - (sum / n).powi(2) < 100. {
        return None;
    }
    let dx = shift.0.round_ties_even().clamp(-457., 457.) as i32;
    let dy = shift.1.round_ties_even() as i32;
    let (l, t) = ((x + dx.min(0) - 110).max(0), (y + dy.min(0) - 72).max(80));
    let (rw, rh) = (
        (r + dx.max(0) + 110).min(1280) - l,
        (b + dy.max(0) + 72).min(720) - t,
    );
    let region = cv.gray(&crop(current, l, t, rw, rh), rw as usize);
    let scores = cv.gray_coeff(&region, rw as usize, &gray, w as usize);
    let sw = (rw - w + 1) as usize;
    let (i, &score) = scores
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| b.total_cmp(a))?;
    if score < 0.84 {
        return None;
    }
    let (u, v) = (i % sw, i / sw);
    if scores.iter().enumerate().any(|(i, &s)| {
        ((i % sw).abs_diff(u) > w as usize / 2 || (i / sw).abs_diff(v) > h as usize / 2)
            && s as f64 > score as f64 - 0.1
    }) {
        return None;
    }
    let (a, b) = (l + u as i32, t + v as i32);
    if (x - a).abs() < 2 && (y - b).abs() < 2 && dx.abs() > 45 {
        return None;
    }
    let diff: usize = crop(current, a, b, w, h)
        .iter()
        .zip(&patch)
        .map(|(&x, &y)| x.abs_diff(y) as usize)
        .sum();
    (diff <= 22 * patch.len()).then_some(Detection {
        rect: [a, b, a + w, b + h].map(f64::from),
        warning: None,
        ..d
    })
}

impl<H: Host> Run<H> {
    pub fn associate(
        &mut self,
        f: &Image<H>,
        p: &mut Pursuit<H>,
        plan: &Plan,
        dt: f64,
        searching: bool,
        watching: bool,
    ) -> Result<(Option<Detection>, Vec<Detection>, bool)> {
        let d = p.state.target;
        if searching && !plan.running {
            self.segment(f)?;
            self.coastal(f)?;
        }
        p.state.motion.predict(dt, p.expected);
        let pred = p.state.motion.pos;
        let scale = self.io.scale();
        let shift = if searching || ((d.id >= 5 || plan.running) && p.state.misses > 0) {
            project(
                p.base_yaw + p.dir * p.swept,
                self.pitch - p.base_pitch,
                scale,
            )
        } else {
            p.expected
        };
        if let Some(old) = p.reference.take().filter(|_| {
            plan.running
                && p.state.misses == 0
                && self.terrain.reefs.is_empty()
                && !p.close
                && d.score >= 0.45
                && plan.steer.ahead > 210.
        }) {
            if let Some(hit) = crab_patch(&self.cv, old.pixels(), f.pixels(), d, shift) {
                if (self.feet() - hit.center().1) / scale > 210.
                    && !self.terrain.deep(hit.center())
                    && (watching || !self.prompt(f, true))
                {
                    return Ok((Some(hit), vec![hit], false));
                }
            }
        }
        let associate = |hits: &[Detection]| {
            if d.species() != 5 {
                return d.associate(hits, shift);
            }
            let cost = |v: &Detection| dist(v.center(), pred);
            let nearest = hits
                .iter()
                .filter(|v| v.species() == 5)
                .min_by(|a, b| cost(a).total_cmp(&cost(b)));
            if let Some(v) = nearest.filter(|v| cost(v) <= 120.) {
                return Some(*v);
            }
            if shift.0.hypot(shift.1) >= 40. {
                d.reacquire(hits, 32.)
            } else {
                None
            }
        };
        let lock = &p.state.lock;
        let min = Some(self.opts.tracking());
        let crop = p.state.misses == 0
            && !lock.waiting
            && !p.stepped
            && d.species() == 7
            && p.state.step % 6 != 0;
        let mut hits = if crop {
            self.crop(f, pred, min)?
        } else {
            vec![]
        };
        let mut matched = associate(&hits);
        let full = matched.is_none();
        if full {
            if crop {
                self.stop()?;
            }
            hits = self.detect(
                f,
                Scan {
                    confidence: min,
                    locked: Some(d),
                    shift,
                    watch: watching.then_some(p.until),
                    ..Default::default()
                },
            )?;
            matched = associate(&hits).or_else(|| d.warning_match(&hits, shift));
            if matched.is_none() && lock.confirmed && (lock.offset != 0 || p.state.misses >= 12) {
                let reliable: Vec<_> = hits
                    .iter()
                    .copied()
                    .filter(|v| v.score >= self.opts.confidence)
                    .collect();
                matched = d.reacquire(&reliable, lock.radius());
            }
            if matched.is_none() && !matches!(d.species(), 7 | 5) {
                matched = d.reacquire(&hits, 380.);
            }
            if matched.is_none() && plan.running && p.state.misses < 2 {
                matched = d.crab_after_turn(&hits, shift);
            }
        }
        if matched.is_none()
            && lock.confirmed
            && ((lock.exhausted() && p.state.misses > 0 && p.state.misses % 3 == 0)
                || p.empty >= p.limit() - 1)
            && !lock.waiting
            && !p.stepped
        {
            let (x, y) = d.center();
            let local = self.crop(f, (x + shift.0, y + shift.1), min)?;
            matched = d.warning_match(&local, shift).or_else(|| associate(&local));
            hits.extend(local);
        }
        if d.species() == 5 && matched.is_none() && full && !crop {
            let local = self.crop(f, pred, min)?;
            matched = associate(&local);
            hits.extend(local.into_iter().filter(|v| matches!(v.id, 5 | 6 | 9)));
        }
        if (lock.waiting || p.stepped || (lock.front && matched.is_some_and(|v| v.id == 7)))
            && matched.is_none_or(|v| v.pose().is_none())
        {
            let local = self.crop(f, matched.map_or(pred, Detection::center), min)?;
            if !local.is_empty() {
                hits.extend_from_slice(&local);
                let warnings: Vec<_> = local
                    .iter()
                    .copied()
                    .filter(|v| v.pose().is_some())
                    .collect();
                matched = if let Some(found) = matched {
                    let frontal: Vec<_> = local
                        .iter()
                        .copied()
                        .filter(|v| v.id == 8 && v.score >= self.opts.confidence)
                        .collect();
                    found
                        .associate(&warnings, (0., 0.))
                        .or_else(|| found.warning_match(&warnings, (0., 0.)))
                        .or_else(|| found.associate(&frontal, (0., 0.)))
                        .or(Some(found))
                } else {
                    let candidates: Vec<_> = local
                        .into_iter()
                        .filter(|v| {
                            v.pose().is_some()
                                || v.id == 8
                                || !hits
                                    .iter()
                                    .any(|o| o.species() != 7 && dist(o.center(), v.center()) < 55.)
                        })
                        .collect();
                    d.associate(&candidates, shift)
                        .or_else(|| d.warning_match(&warnings, shift))
                };
            }
        }
        if full && matched.is_some_and(|v| matches!(v.id, 1 | 2)) {
            p.reference = Some(f.clone());
        }
        Ok((matched, hits, full))
    }
}
