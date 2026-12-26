/// One armed cast. All timestamps are seconds on the same monotonic clock.
pub struct KnockTimer {
    released_at: f64,
    anchor: f64,
    last_check: Option<f64>,
}

impl KnockTimer {
    pub fn new(released_at: f64, landing_delay: f64) -> Self {
        Self {
            released_at,
            anchor: released_at + landing_delay.max(0.0),
            last_check: None,
        }
    }

    pub fn landed_at(&self, landing_delay: f64) -> f64 {
        self.released_at + landing_delay
    }

    pub fn signal_recent(age: f64, landing_delay: f64, silence_seconds: f64) -> bool {
        age <= landing_delay + silence_seconds + 1.0
    }

    /// Allow cast confirmation on the first poll. Later pauses restart only
    /// the silence clock, keeping knocks from the original landing onwards.
    pub fn touch(&mut self, now: f64, landing_delay: f64, silence_seconds: f64) {
        let (baseline, limit) = match self.last_check {
            Some(previous) => (previous, 1.5),
            None => (self.landed_at(landing_delay), silence_seconds),
        };
        if now - baseline > limit {
            self.anchor = now;
        }
        self.last_check = Some(now);
    }

    pub fn silent_seconds(&self, now: f64, last_knock: Option<f64>) -> f64 {
        let since = last_knock
            .filter(|&t| t > self.anchor)
            .unwrap_or(self.anchor);
        (now - since).max(0.0)
    }
}
