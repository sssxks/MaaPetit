//! Sampling and confirmation for a fish leaving a cast.
#[derive(Default)]
pub struct Escape {
    appeared: Option<f64>,
    last: Option<f64>,
    missing: u8,
}

impl Escape {
    /// 1280x720 desktop and normalized touch observations use the same units.
    pub fn nearby([x, y]: [f64; 2], [cx, cy]: [f64; 2]) -> bool {
        (x - cx).powi(2) + (y - cy).powi(2) <= 185.0 * 185.0
    }

    /// Only a clear line-out frame can count against a waiting fish.
    /// An obscured HUD cancels a sequence of absences without changing
    /// the time when the line first appeared.
    pub fn check_line(&mut self, now: f64, visible: bool) -> bool {
        if !visible {
            self.sample(true);
            return false;
        }
        let start = *self.appeared.get_or_insert(now);
        self.due(now, start)
    }

    pub fn due(&mut self, now: f64, start: f64) -> bool {
        let last = self.last.get_or_insert(start);
        if now - start < 7.5 || now - *last < 0.45 {
            return false;
        }
        *last = now;
        true
    }

    pub fn sample(&mut self, nearby: bool) -> bool {
        self.missing = if nearby {
            0
        } else {
            self.missing.saturating_add(1)
        };
        self.missing >= 3
    }
}
