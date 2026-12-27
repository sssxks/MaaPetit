//! Measure the first downward bobber motion after the landing splash.
//! This is an observation only. The hook icon still decides when to reel.
use crate::Center;

const WIDTH: usize = 1280;
const HEIGHT: usize = 576;
type Pixel = [u8; 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dip {
    Unlocated,
    Watching,
    Observed(u64),
}

pub struct Bobber {
    anchor: [usize; 2],
    state: State,
}

enum State {
    Seeking,
    Settling(Rest, u64),
    Watching(Rest, Option<u64>),
    Observed(Rest, u64),
}

#[derive(Clone, Copy)]
struct Rest {
    center: [usize; 2],
    area: usize,
    tint: Tint,
}

#[derive(Clone, Copy)]
enum Tint {
    Orange,
    Rose,
}

impl Tint {
    fn matches(self, b: u8, g: u8, r: u8) -> bool {
        match self {
            Self::Orange => {
                r >= 145 && g >= 62 && r.saturating_sub(g) >= 36 && r.saturating_sub(b) > 58
            }
            // In the blue light before sunrise, blue slightly exceeds
            // green on the float. Pale line highlights stay near grey.
            Self::Rose => {
                (104..=210).contains(&r)
                    && g >= 54
                    && b >= g.saturating_sub(4)
                    && b <= g.saturating_add(28)
                    && r.saturating_sub(g) >= 16
                    && r >= b
            }
        }
    }
}

impl Bobber {
    /// Aim coordinates are in the same centered 1280×720 view as the reticle.
    pub fn new([x, y]: Center) -> Option<Self> {
        if !(0.0..1280.).contains(&x) || !(0.0..720.).contains(&y) {
            return None;
        }
        let anchor = [128 + (x * 0.8) as usize, (y * 0.8) as usize];
        Some(Self {
            anchor,
            state: State::Seeking,
        })
    }

    /// Search center on the original 1280×576 frame. A diagnostic crop
    /// must include the same water even when no stable float is found.
    pub fn anchor(&self) -> [u32; 2] {
        self.anchor.map(|x| x as u32)
    }

    /// Stable position before the first dip, in the reticle's coordinate system.
    /// A splash or a single plausible patch is not a reference.
    pub fn rest(&self) -> Option<Center> {
        let rest = match self.state {
            State::Watching(rest, _) | State::Observed(rest, _) => rest,
            State::Seeking | State::Settling(..) => return None,
        };
        let [x, y] = rest.center;
        Some([(x as f64 - 128.) / 0.8, y as f64 / 0.8])
    }

    /// Timestamp at image delivery, in milliseconds since the completed release.
    pub fn observe(&mut self, bgra: &[u8], ms: u64) -> Dip {
        if bgra.len() != WIDTH * HEIGHT * 4 || ms < 1700 {
            return Dip::Unlocated;
        }
        let frame = bgra.as_chunks::<4>().0;
        match self.state {
            State::Seeking => {
                // Once the splash is over, establish a single fixed reference.
                // Reacquiring late risks confusing a second knock for the first.
                if ms <= 2600
                    && let Some(rest) = locate(frame, self.anchor)
                {
                    self.state = State::Settling(rest, ms);
                }
                Dip::Unlocated
            }
            State::Settling(rest, since) => {
                let age = ms.saturating_sub(since);
                if age > 300 || !patch(frame, rest.center, 16, rest.tint).stable(rest) {
                    self.state = State::Seeking;
                } else if age >= 140 {
                    self.state = State::Watching(rest, None);
                    return Dip::Watching;
                }
                Dip::Unlocated
            }
            State::Watching(rest, ref mut candidate) => {
                let sample = patch(frame, rest.center, 16, rest.tint);
                // Fish can obscure the float almost completely. Accept disappearance
                // only with a local wake. A lone bright wave cannot trigger a dip.
                let down = sample.area >= 6 && sample.y_sum >= (rest.center[1] + 3) * sample.area;
                let submerged = sample.area * 2 < rest.area && sample.foam >= 24;
                if !down && !submerged {
                    *candidate = None;
                } else if let Some(t) = *candidate
                    && ms.saturating_sub(t) <= 145
                {
                    if ms.saturating_sub(t) >= 24 {
                        self.state = State::Observed(rest, t);
                        return Dip::Observed(t);
                    }
                } else {
                    *candidate = Some(ms);
                }
                Dip::Watching
            }
            State::Observed(_, t) => Dip::Observed(t),
        }
    }
}

#[derive(Default)]
struct Patch {
    x_sum: usize,
    y_sum: usize,
    area: usize,
    foam: usize,
}

impl Patch {
    fn stable(&self, reference: Rest) -> bool {
        let [x, y] = reference.center;
        self.area >= 24
            && self.area <= 120
            && self.x_sum.abs_diff(x * self.area) <= self.area * 3
            && self.y_sum.abs_diff(y * self.area) <= self.area * 2
    }
}

fn patch(frame: &[Pixel], [cx, cy]: [usize; 2], radius: usize, tint: Tint) -> Patch {
    let mut p = Patch::default();
    for y in cy.saturating_sub(radius)..=(cy + radius).min(HEIGHT - 1) {
        for x in cx.saturating_sub(radius)..=(cx + radius).min(WIDTH - 1) {
            let [b, g, r, _] = frame[y * WIDTH + x];
            if tint.matches(b, g, r) {
                p.area += 1;
                p.x_sum += x;
                p.y_sum += y;
            }
            if g >= 180 && r >= 166 && b >= 120 && g.abs_diff(r) < 45 {
                p.foam += 1;
            }
        }
    }
    p
}

fn locate(frame: &[Pixel], anchor: [usize; 2]) -> Option<Rest> {
    // Prefer the daylight response. Once settled, keep the same
    // tint for both frames of the dip so illumination cannot switch it.
    [Tint::Orange, Tint::Rose]
        .into_iter()
        .find_map(|tint| locate_tint(frame, anchor, tint))
}

fn rose_body(frame: &[Pixel], [x, y]: [usize; 2]) -> bool {
    if x < 3 || x + 3 >= WIDTH || y < 2 || y + 7 >= HEIGHT {
        return false;
    }
    let mut strong = 0;
    let mut pale = 0;
    for row in y - 2..=y + 7 {
        for &[b, g, r, _] in &frame[row * WIDTH + x - 3..=row * WIDTH + x + 3] {
            if row <= y + 2 {
                strong += usize::from(r.saturating_sub(g) >= 26 && r.saturating_sub(b) >= 16);
            } else {
                pale += usize::from(b >= 150 && g >= 140 && r >= 120 && r <= g.saturating_add(22));
            }
        }
    }
    strong >= 16 || pale >= 12
}

fn locate_tint(frame: &[Pixel], anchor: [usize; 2], tint: Tint) -> Option<Rest> {
    let p = patch(frame, anchor, 64, tint);
    if !(28..=120).contains(&p.area) {
        return None;
    }
    let center = [
        (p.x_sum + p.area / 2) / p.area,
        (p.y_sum + p.area / 2) / p.area,
    ];
    // The top of the float is compact, even when waves pass across the line.
    let body = patch(frame, center, 8, tint);
    if body.area * 10 < p.area * 9 {
        return None;
    }
    // Discard isolated bright flecks on a broader red surface such as
    // the sleeve of the character. These can also form a compact tip.
    let [cx, cy] = center;
    let mut outside = 0;
    for y in cy.saturating_sub(16)..=(cy + 16).min(HEIGHT - 1) {
        for x in cx.saturating_sub(16)..=(cx + 16).min(WIDTH - 1) {
            if x.abs_diff(cx) <= 8 && y.abs_diff(cy) <= 8 {
                continue;
            }
            let [b, g, r, _] = frame[y * WIDTH + x];
            if r.saturating_sub(g) >= 10 && r > b {
                outside += 1;
            }
        }
    }
    if outside >= 100 {
        return None;
    }
    // At night blue reflections can nearly cancel the rose tip's
    // red excess. Require its paler lower half when the core is faint.
    if matches!(tint, Tint::Rose) && !rose_body(frame, center) {
        return None;
    }
    Some(Rest {
        center,
        area: p.area,
        tint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn float(down: usize) -> Vec<u8> {
        let mut frame = vec![0; WIDTH * HEIGHT * 4];
        for y in 290 + down..297 + down {
            for x in 644..653 {
                let i = (y * WIDTH + x) * 4;
                frame[i..i + 4].copy_from_slice(&[70, 110, 205, 255]);
            }
        }
        frame
    }

    #[test]
    fn first_sustained_dip_survives_jitter_and_repeated_knocks() {
        let mut tracker = Bobber::new([640., 360.]).unwrap();
        let up = float(0);
        let dip = float(6);
        for ms in [1020, 1080, 1710, 1770] {
            assert_eq!(tracker.observe(&up, ms), Dip::Unlocated);
            assert_eq!(tracker.rest(), None);
        }
        assert_eq!(tracker.observe(&up, 1860), Dip::Watching);
        assert_eq!(tracker.rest(), Some([650., 366.25]));
        assert_eq!(tracker.observe(&dip, 1930), Dip::Watching);
        assert_eq!(tracker.observe(&up, 1980), Dip::Watching);
        for ms in [2600, 2900, 2901] {
            assert_eq!(tracker.observe(&dip, ms), Dip::Watching);
        }
        for ms in [2940, 3100, 3600] {
            assert_eq!(tracker.observe(&dip, ms), Dip::Observed(2900));
            assert_eq!(tracker.rest(), Some([650., 366.25]));
        }
    }

    #[test]
    fn dim_float_still_needs_a_compact_reference_and_a_confirmed_dip() {
        let paint = |dy: usize, color| {
            let mut pixels = float(dy);
            for p in pixels.as_chunks_mut::<4>().0 {
                if p[3] != 0 {
                    *p = color;
                }
            }
            pixels
        };
        let mut tracker = Bobber::new([640., 360.]).unwrap();
        let rose = [111, 101, 139, 255];
        let up = paint(0, rose);
        let dip = paint(5, rose);
        assert_eq!(
            tracker.observe(&paint(0, [165, 175, 190, 255]), 1700),
            Dip::Unlocated
        );
        assert_eq!(tracker.observe(&up, 1750), Dip::Unlocated);
        assert_eq!(tracker.observe(&up, 1890), Dip::Watching);
        // A second orange object below the reference is not a knock.
        for t in [1990, 2030] {
            assert_eq!(tracker.observe(&float(5), t), Dip::Watching);
        }
        assert_eq!(tracker.observe(&dip, 2110), Dip::Watching);
        assert_eq!(tracker.observe(&dip, 2150), Dip::Observed(2110));
    }

    #[test]
    fn a_low_contrast_night_tip_needs_the_pale_base_and_a_clear_margin() {
        let mut tracker = Bobber::new([640., 360.]).unwrap();
        let mut im = float(0);
        for p in im.as_chunks_mut::<4>().0 {
            if p[3] != 0 {
                *p = [127, 103, 134, 255];
            }
        }
        for t in [1700, 1850] {
            assert_eq!(tracker.observe(&im, t), Dip::Unlocated);
        }
        for y in 297..301 {
            for x in 645..652 {
                im[(y * WIDTH + x) * 4..][..4].copy_from_slice(&[204, 179, 167, 255]);
            }
        }
        let mut shirt = im.clone();
        for y in 280..306 {
            for x in 656..663 {
                shirt[(y * WIDTH + x) * 4..][..4].copy_from_slice(&[88, 78, 101, 255]);
            }
        }
        for t in [1880, 2040] {
            assert_eq!(tracker.observe(&shirt, t), Dip::Unlocated);
        }
        assert_eq!(tracker.observe(&im, 2100), Dip::Unlocated);
        assert_eq!(tracker.observe(&im, 2250), Dip::Watching);
        assert_eq!(tracker.rest(), Some([650., 366.25]));
    }

    #[test]
    fn disappearance_needs_a_wake_and_a_stable_reference() {
        let mut tracker = Bobber::new([640., 360.]).unwrap();
        let mut image = float(0);
        tracker.observe(&image, 1710);
        assert_eq!(tracker.observe(&image, 1870), Dip::Watching);
        image.fill(0);
        for ms in [2100, 2200] {
            assert_eq!(tracker.observe(&image, ms), Dip::Watching);
        }
        for x in 635..665 {
            let i = (290 * WIDTH + x) * 4;
            image[i..i + 4].fill(245);
        }
        assert_eq!(tracker.observe(&image, 2710), Dip::Watching);
        assert_eq!(tracker.observe(&image, 2750), Dip::Observed(2710));
        let mut lost = Bobber::new([640., 360.]).unwrap();
        for ms in [2710, 2750] {
            assert_eq!(lost.observe(&image, ms), Dip::Unlocated);
        }
    }
}
