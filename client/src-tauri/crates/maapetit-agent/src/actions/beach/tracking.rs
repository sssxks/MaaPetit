use super::{Detection as Hit, Point};

const MAX_PROJECTION: f64 = 1280. / 3. + 30.;
pub(super) fn dist(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
pub(super) fn project(yaw: f64, pitch: i32, scale: f64) -> Point {
    (
        -900. * yaw.clamp(-55., 55.).to_radians().tan(),
        -0.23 * pitch as f64 * scale,
    )
}
pub(super) fn priority(list: impl IntoIterator<Item = Hit>) -> Option<Hit> {
    let key = |d: &Hit| (d.tier(), dist(d.center(), (640., 420.)), -d.score);
    list.into_iter()
        .filter(|d| d.id <= 10)
        .min_by(|a, b| key(a).partial_cmp(&key(b)).unwrap())
}
impl Hit {
    pub fn species(self) -> u8 {
        match self.id {
            7..=9 => 7,
            5 | 6 => 5,
            id => id,
        }
    }
    pub fn tier(self) -> u8 {
        match self.species() {
            7 => 0,
            5 => 1,
            10 => 2,
            0..=4 => 3,
            _ => 99,
        }
    }
    pub fn pose(self) -> Option<u8> {
        self.warning.or(matches!(self.id, 6 | 9).then_some(self.id))
    }
    pub fn distant(self, scale: f64) -> bool {
        self.id == 7 && self.center().1 < 360. - 120. * scale
    }
    pub fn preempt(self, hits: &[Hit], min: f64) -> Option<Hit> {
        priority(
            hits.iter()
                .copied()
                .filter(|d| d.tier() < self.tier() && d.score >= min && d.center().1 >= 80.),
        )
    }
    pub fn overlaps(self, scale: f64) -> bool {
        let [a, b, c, d] = self.rect;
        let (x, y) = self.center();
        (a <= 705. && c >= 575. && b <= 360. + 210. * scale && d >= 360. + 75. * scale)
            || ((x - 640.).abs() <= 135. && y >= 360. + 95. * scale)
    }
    pub fn pitch(self, scale: f64, chase: i32) -> i32 {
        let (x, y) = self.center();
        if self.id > 10
            || y > 560.
            || (x - 640.).abs() > if self.species() == 7 { 360. } else { 250. }
        {
            return 0;
        }
        if self.overlaps(scale) {
            return 540;
        }
        let (y, start, end) = if self.id >= 5 {
            (
                y - project(0., chase, scale).1,
                360. - 210. * scale,
                360. + 20. * scale,
            )
        } else {
            (y, 360. - 100. * scale, 360. + 70. * scale)
        };
        (540. * ((y - start) / (end - start).max(1.)).clamp(0., 1.)).round_ties_even() as i32
    }
    fn shifted(self, (x, y): Point) -> Self {
        let [a, b, c, d] = self.rect;
        Self {
            rect: [a + x, b + y, c + x, d + y],
            ..self
        }
    }
    pub fn warning_match(self, hits: &[Hit], shift: Point) -> Option<Hit> {
        if self.species() != 7 {
            return None;
        }
        let projected = self.shifted(shift);
        let overlap = |d: &Hit| self.iou(*d).max(projected.iou(*d));
        hits.iter()
            .filter(|d| d.id == 6 && overlap(d) >= 0.25)
            .max_by(|a, b| overlap(a).total_cmp(&overlap(b)))
            .map(|d| Self {
                id: self.id,
                warning: Some(6),
                ..*d
            })
    }
    pub fn associate(self, hits: &[Hit], (mut dx, mut dy): Point) -> Option<Hit> {
        if self.id > 10 {
            return None;
        }
        let [a, b, c, d] = self.rect;
        let base = (c - a).max(d - b).clamp(64., 125.);
        let motion = dx.hypot(dy);
        let moving = motion.is_finite() && motion > 0.;
        let projection = if moving {
            motion.min(MAX_PROJECTION)
        } else {
            0.
        };
        if moving {
            dx *= projection / motion;
            dy *= projection / motion;
        }
        let gain = projection * 0.25;
        let refs = [
            (self, (base / 2.).max(base - projection)),
            (self.shifted((dx, dy)), (base + gain).min(125.)),
        ];
        let mut best = None;
        let mut key = None;
        let same = hits
            .iter()
            .copied()
            .filter(|v| v.species() == self.species());
        for hit in same.clone() {
            for (idx, (r, radius)) in refs.iter().take(if moving { 2 } else { 1 }).enumerate() {
                let overlap = r.iou(hit);
                let distance = dist(r.center(), hit.center());
                if overlap < 0.25 && distance > *radius {
                    continue;
                }
                let rank = if idx == 0 {
                    0
                } else if overlap >= 0.25 || distance <= base.max(gain) {
                    1
                } else {
                    -1
                };
                let k = Some((
                    rank,
                    if overlap >= 0.25 { overlap } else { 0. },
                    -distance,
                    hit.score,
                ));
                if k > key {
                    key = k;
                    best = Some(hit);
                }
            }
        }
        if best.is_some() || !moving || motion < 40. {
            return best;
        }
        let (x, y) = self.center();
        let cost = |v: &Hit| dist(v.center(), (x + dx, y + dy));
        same.filter(|v| {
            let (u, w) = v.center();
            (dx.abs() < 40. || (u - x) * dx >= -60.) && (w - y).abs() <= 220. && cost(v) <= 460.
        })
        .min_by(|a, b| cost(a).total_cmp(&cost(b)))
    }
    pub fn crab_after_turn(self, hits: &[Hit], (dx, dy): Point) -> Option<Hit> {
        if !matches!(self.id, 1 | 2) || dx.abs() < 60. {
            return None;
        }
        let mut crabs = hits.iter().filter(|d| matches!(d.id, 1 | 2));
        let candidate = *crabs.next()?;
        let (x, y) = self.center();
        let (u, v) = candidate.center();
        (crabs.next().is_none()
            && candidate.id != self.id
            && candidate.score >= 0.45
            && (v - y - dy).abs() <= 46.
            && (u - (x + dx.clamp(-MAX_PROJECTION, MAX_PROJECTION))).abs() <= 72.)
            .then_some(candidate)
    }
    pub fn reacquire(self, hits: &[Hit], radius: f64) -> Option<Hit> {
        let cost = |v: &Hit| dist(v.center(), self.center());
        hits.iter()
            .copied()
            .filter(|v| self.id <= 10 && v.species() == self.species() && cost(v) <= radius)
            .min_by(|a, b| cost(a).total_cmp(&cost(b)))
    }
}
