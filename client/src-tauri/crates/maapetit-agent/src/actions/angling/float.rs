//! Recheck the release point only after the tool selector has vanished.
//! A stale or covered HUD cannot count as a missing shadow.
use super::Result;
use petit_game::Escape;
use petit_task::CastObservation;

pub(super) struct Float {
    pub released: u64,
    drop: [i32; 2],
    appeared: Option<f64>,
    escape: Escape,
}

impl Float {
    pub(super) fn new(released: u64, drop: [i32; 2]) -> Self {
        Self {
            released,
            drop,
            appeared: None,
            escape: Escape::default(),
        }
    }

    pub(super) fn departed(
        &mut self,
        at: f64,
        sample: &CastObservation,
        nearby: impl FnOnce([i32; 2]) -> Result<bool>,
    ) -> Result<bool> {
        if !sample.line_out || sample.ready || sample.bite {
            self.escape.sample(true);
            return Ok(false);
        }
        let start = *self.appeared.get_or_insert(at);
        if !self.escape.due(at, start) {
            return Ok(false);
        }
        Ok(self.escape.sample(nearby(self.drop)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_three_spaced_absences_with_a_visible_line_end_the_wait() {
        let mut float = Float::new(1000, [456, 310]);
        let mut sample = CastObservation::default();
        assert!(!float.departed(1.2, &sample, |_| panic!()).unwrap());
        sample.line_out = true;
        for t in [2., 8.6, 9.49] {
            assert!(!float.departed(t, &sample, |_| panic!()).unwrap());
        }
        let absent = |drop| {
            assert_eq!(drop, [456, 310]);
            Ok(false)
        };
        assert!(!float.departed(9.5, &sample, absent).unwrap());
        assert!(!float.departed(9.8, &sample, |_| panic!()).unwrap());
        assert!(!float.departed(10., &sample, absent).unwrap());
        sample.line_out = false;
        assert!(!float.departed(10.4, &sample, |_| panic!()).unwrap());
        sample.line_out = true;
        assert!(!float.departed(10.6, &sample, absent).unwrap());
        assert!(!float.departed(11.1, &sample, absent).unwrap());
        assert!(!float.departed(11.6, &sample, |_| Ok(true)).unwrap());
        assert!(!float.departed(12.1, &sample, absent).unwrap());
        assert!(!float.departed(12.6, &sample, absent).unwrap());
        assert!(float.departed(13.1, &sample, absent).unwrap());
        sample.bite = true;
        assert!(!float.departed(13.6, &sample, |_| panic!()).unwrap());
    }
}
