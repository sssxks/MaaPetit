//! Extra observations available during desktop camera verification.
#[derive(Default)]
pub struct Escape {
    last: Option<f64>,
    missing: u8,
}

impl Escape {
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

#[derive(Default)]
pub enum Verify {
    #[default]
    Settle,
    Shift,
    Recheck,
    Accepted,
    Rejected,
    Restore,
}

impl Verify {
    pub fn observe(&mut self, matched: bool) -> Result<(), &'static str> {
        use Verify::*;
        *self = match (&*self, matched) {
            (Settle, true) => Shift,
            (Settle, false) => Rejected,
            (Shift | Recheck, true) => Accepted,
            (Shift, false) => Recheck,
            (Recheck, false) => Restore,
            _ => return Err("verification already complete"),
        };
        Ok(())
    }
}
