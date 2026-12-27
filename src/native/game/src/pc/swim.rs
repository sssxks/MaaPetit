//! Fish displacement measured between two reticle frames in desktop pixels.
use super::flick::norm;

#[derive(Clone, Copy, Debug, Default)]
pub struct SwimTrack {
    velocity: [f64; 2],
    samples: u32,
    ahead: [f64; 2],
}

/// Displacement inferred from the mouse response is less reliable than
/// displacement measured against the registered background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwimSource {
    Background,
    Mouse,
}

impl SwimTrack {
    pub fn velocity(&self) -> [f64; 2] {
        self.velocity
    }
    pub fn samples(&self) -> u32 {
        self.samples
    }
    pub fn ahead(&self) -> [f64; 2] {
        self.ahead
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, delta: [f64; 2], dt: f64, latency: f64, source: SwimSource) {
        let (min_move, min_speed, first_limit, limit, trust) = match source {
            SwimSource::Background => (5., 25., 15., 55., 0.88),
            SwimSource::Mouse => (10., 38., 9., 36., 0.68),
        };
        if !(0.05..=0.75).contains(&dt) || norm(delta) < min_move {
            return self.reset();
        }
        let mut v = delta.map(|d| d / dt);
        let speed = norm(v);
        if !(min_speed..=240.).contains(&speed) {
            return self.reset();
        }

        if self.samples > 0 {
            let [ox, oy] = self.velocity;
            let previous = norm(self.velocity);
            // A sharp change is more likely a different fish than a turn.
            if v[0] * ox + v[1] * oy < 0.9 * speed * previous || speed < 0.45 * previous {
                return self.reset();
            }
            if speed <= 1.7 * previous {
                v = [0.35 * ox + 0.65 * v[0], 0.35 * oy + 0.65 * v[1]];
            }
        }
        self.samples = self.samples.saturating_add(1);
        self.velocity = v;
        let (cap, confidence) = if self.samples == 1 {
            (first_limit, 0.30)
        } else {
            (limit, trust)
        };
        let seconds = (cap / norm(v)).min(latency.clamp(0.08, 0.40) * confidence);
        self.ahead = v.map(|speed| speed * seconds);
    }
}

#[test]
fn repeated_displacements_increase_lead_but_a_reversal_clears_it() {
    use SwimSource::{Background, Mouse};
    let mut track = SwimTrack::default();
    track.update([60., 0.], 0.3, 0.3, Background);
    assert_eq!(track.ahead(), [15., 0.]);
    track.update([60., 0.], 0.3, 0.3, Background);
    assert!((track.ahead()[0] - 52.8).abs() < 1e-9);
    track.update([-50., 0.], 0.3, 0.3, Background);
    assert_eq!(track.samples(), 0);
    assert_eq!(track.ahead(), [0., 0.]);
    track.update([-50., 0.], 0.3, 0.3, Mouse);
    assert_eq!(track.ahead(), [-9., 0.]);
    track.update([-50., 0.], 0.8, 0.3, Mouse);
    assert_eq!(track.samples(), 0);
}
