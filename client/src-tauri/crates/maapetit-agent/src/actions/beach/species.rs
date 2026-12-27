use super::{
    motion::{steer, Motion, Steering, Walk},
    tracking::{dist, priority},
    Detection,
};

#[derive(Default)]
pub(super) struct Lock {
    pub sightings: u32,
    pub confirmed: bool,
    pub offset: i8,
    pub trips: i8,
    pub swept: bool,
    peak: i8,
    pub returning: bool,
    pub streak: u32,
    since: f64,
    next_side: i8,
    pub next_step: f64,
    pub prompts: u32,
    pub front: bool,
    pub waiting: bool,
    pub lowered: u8,
}
impl Lock {
    pub fn limit(&self) -> i8 {
        (2 + self.trips).min(4)
    }
    pub fn exhausted(&self) -> bool {
        self.trips >= 3
    }
    pub fn radius(&self) -> f64 {
        180. + (self.peak - 1).max(0) as f64 * 30.
    }
    pub fn sides(&self, x: f64) -> impl Iterator<Item = i8> {
        let first = if self.offset != 0 {
            self.offset.signum()
        } else if self.next_side != 0 {
            self.next_side
        } else if x >= 640. {
            -1
        } else {
            1
        };
        [first, -first].into_iter().skip(if self.exhausted() {
            2
        } else {
            usize::from(self.offset != 0 && self.returning)
        })
    }
    pub fn stepped(&mut self, side: i8, now: f64) {
        let before = self.offset.abs();
        if before == 0 {
            self.next_side = -side;
        }
        self.offset += side;
        let n = self.offset.abs();
        self.peak = self.peak.max(n);
        if n == 0 {
            self.trips += 1;
        }
        self.returning = n > 0 && (n < before || n >= self.limit());
        self.next_step = now + if n >= self.limit() { 0.20 } else { 0. };
    }
    fn claws(&mut self, target: Option<Detection>, confidence: f64) {
        if let Some(t) = target {
            self.front |= matches!(t.id, 8 | 9);
            if t.pose() == Some(9) {
                self.waiting = true;
                self.front = true;
            }
        }
        if !self.waiting {
            return;
        }
        if target.is_some_and(|t| {
            matches!(t.id, 7 | 8) && t.pose().is_none() && t.score >= confidence.max(0.35)
        }) {
            self.lowered += 1;
            if self.lowered >= 3 {
                self.waiting = false;
                self.lowered = 0;
            }
        } else {
            self.lowered = 0;
        }
    }
    fn observe(&mut self, t: Detection, now: f64, confidence: f64, scale: f64) -> bool {
        if t.species() != 7 || t.warning.is_some() || t.score < confidence {
            self.streak = 0;
            return false;
        }
        if self.streak == 0 {
            self.since = now
        }
        self.streak += 1;
        if self.confirmed {
            if self.streak >= 3 {
                self.offset = 0;
                self.peak = 0;
                self.trips = 0;
                self.swept = false;
                self.returning = false;
                self.next_step = 0.;
            } else if self.offset != 0 {
                self.returning = true;
            }
            return false;
        }
        self.sightings = self.sightings.max(self.streak);
        if self.streak < 3 || (t.distant(scale) && now - self.since < 0.40) {
            return false;
        }
        self.confirmed = true;
        self.swept = false;
        true
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) enum Decision {
    Approach,
    Wait,
    Hold,
    Tap,
    Release,
}
pub(super) struct Plan {
    pub action: Decision,
    pub steer: Steering,
    pub near: bool,
    pub running: bool,
    pub locked: bool,
}
pub(super) struct Chase {
    pub target: Detection,
    pub motion: Motion,
    pub lock: Lock,
    pub misses: u32,
    pub prompts: u32,
    pub step: u32,
    pub occluded: bool,
    pub escape: f64,
    pub angle: f64,
    pub pending: Option<Detection>,
    pub raised_only: bool,
    lang_frames: u32,
    pub conflicts: u32,
}
impl Chase {
    pub fn new(target: Detection) -> Self {
        Self {
            target,
            motion: Motion::new(target.center()),
            lock: Lock::default(),
            misses: 0,
            prompts: 0,
            step: 0,
            occluded: false,
            escape: 0.,
            angle: 0.,
            pending: None,
            raised_only: target.id == 9,
            lang_frames: 0,
            conflicts: 0,
        }
    }
    pub fn review(
        &mut self,
        matched: Option<Detection>,
        hits: &[Detection],
        confidence: f64,
    ) -> Option<Detection> {
        if !self.raised_only || !self.lock.waiting {
            return None;
        }
        if let Some(t) = matched {
            self.lang_frames = 0;
            if t.pose().is_none() {
                self.raised_only = false;
                self.conflicts = 0;
            } else if self.lock.streak >= 3 {
                self.conflicts = 0;
            }
            return None;
        }
        let nearby = hits.iter().copied().filter(|d| {
            matches!(d.id, 1 | 2 | 5..=10)
                && d.score >= confidence
                && dist(self.target.center(), d.center()) <= 55.
        });
        let candidate = priority(nearby.clone());
        if candidate.is_some_and(|d| d.species() == 7) {
            self.lang_frames = 0;
            self.conflicts = 0;
            return None;
        }
        if candidate.is_some() {
            self.conflicts += 1;
        }
        if candidate.is_none_or(|d| d.species() != 5)
            || nearby.into_iter().any(|d| d.pose().is_some())
        {
            self.lang_frames = 0;
            return None;
        }
        self.lang_frames += 1;
        candidate.filter(|_| self.lang_frames >= 3)
    }
    pub fn preempt(
        &mut self,
        matched: Option<Detection>,
        hits: &[Detection],
        min: f64,
    ) -> Option<Detection> {
        let better = self.target.preempt(hits, min);
        let previous = self.pending.take();
        if let Some(d) = better {
            if self.target.species() == 5
                && d.species() == 7
                && dist(matched.unwrap_or(self.target).center(), d.center()) <= 55.
                && previous.is_none_or(|p| dist(p.center(), d.center()) > 180.)
            {
                self.pending = Some(d);
                return None;
            }
        }
        better
    }
    fn ready(&self, walk: Walk, feet: f64, scale: f64) -> bool {
        if self.prompts >= 3 {
            return true;
        }
        if walk.forward < 0 || (walk.side != 0 && walk.forward == 0) {
            return false;
        }
        let center = 640. + 80. * walk.side as f64;
        let (vx, vy) = self.motion.vel;
        if vx.hypot(vy) < 45. {
            let (x, y) = self.target.center();
            (x - center).abs() <= 80. && (feet - y) / scale <= 215.
        } else {
            let (x, y) = self.motion.lead(0.22);
            (x - center).abs() <= 78. && (-20.0..=135.).contains(&((feet - y) / scale))
        }
    }
    pub fn plan(&mut self, view: Observation) -> Plan {
        use Decision::*;
        let Observation {
            now,
            prompt,
            held,
            walk,
            feet,
            scale,
            pitch,
            confidence,
        } = view;
        let d = self.target;
        self.step += 1;
        self.lock.claws((self.misses == 0).then_some(d), confidence);
        let locked = self.misses == 0 && held && self.lock.observe(d, now, confidence, scale);
        let scale = scale.max(0.5);
        let (x, y) = d.center();
        let radius = (x - 640.).hypot((feet - y) / scale);
        let aim = if d.id <= 2 {
            let (u, v) = self.motion.lead(if radius > 155. { 0.25 } else { 0.12 });
            let cap = ((x - 640.).abs() * 0.5).min(60.);
            (
                x + (u - self.motion.pos.0).clamp(-cap, cap),
                y + v - self.motion.pos.1,
            )
        } else {
            (x, y)
        };
        self.prompts = if prompt { self.prompts + 1 } else { 0 };
        let steer = steer(
            aim,
            (x, y),
            feet,
            scale,
            pitch as f64 / 540.,
            self.escape,
            self.angle,
        );
        let near = dist((x, y), (640., 420.)) <= 75.;
        let action = if d.id < 5 {
            if prompt && self.misses == 0 && (d.id > 2 || self.ready(walk, feet, scale)) {
                Tap
            } else {
                Approach
            }
        } else if d.pose().is_some() {
            Wait
        } else if !held {
            Hold
        } else if prompt
            && (d.id == 10
                || ((self.misses < 4 || self.lock.prompts >= 2)
                    && (near || radius <= 360. || y >= 200.)
                    && (self.misses == 0 || self.occluded)))
        {
            Release
        } else {
            Approach
        };
        Plan {
            action,
            steer,
            near,
            running: d.id <= 2 && !held,
            locked,
        }
    }
}
pub(super) struct Observation {
    pub now: f64,
    pub prompt: bool,
    pub held: bool,
    pub walk: Walk,
    pub feet: f64,
    pub scale: f64,
    pub pitch: i32,
    pub confidence: f64,
}
