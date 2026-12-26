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

/// Reference-pixel limits widen as we establish the identity of one
/// shadow. After the camera turn, the sea occupies a different part of
/// the frame. A valid second sighting can fall outside the patrol strip.
#[derive(Clone, Copy)]
pub enum CoastalReach {
    Patrol,
    Settled,
    Shifted,
}

impl CoastalReach {
    pub fn contains(self, y: f64, distance: f64) -> bool {
        let (top, radius) = match self {
            Self::Patrol => (130., 515.),
            Self::Settled => (125., 520.),
            Self::Shifted => (115., 535.),
        };
        (top..=665.).contains(&y) && distance <= radius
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
    pub fn delay_ms(&self) -> Option<u64> {
        match self {
            Self::Settle => Some(150),
            Self::Shift => Some(120),
            Self::Recheck => Some(100),
            _ => None,
        }
    }

    pub fn yaw(ocean_left: bool) -> i32 {
        if ocean_left { -65 } else { 65 }
    }

    pub fn search<T>(
        &self,
        center: (f64, f64),
        gold: bool,
    ) -> Option<(CoastalReach, petit_task::Nearest<T>)> {
        let (reach, radius) = match self {
            Self::Settle => (CoastalReach::Settled, 95.),
            Self::Shift | Self::Recheck => (CoastalReach::Shifted, 150.),
            _ => return None,
        };
        Some((reach, petit_task::Nearest::new(center, radius, Some(gold))))
    }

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
