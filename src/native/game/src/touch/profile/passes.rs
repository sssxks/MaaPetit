//! Measure how often a wider gate could help *before* changing where we walk.
//! A pass is a short, compatible sequence of single-shadow detections. It
//! doesn't establish identity when a fish leaves the frame and comes back.
use super::Sighting;
use petit_hud::{OutOfReach, near_sea, water_target};
use serde::Serialize;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Band {
    Shallows,
    Farther,
    Below,
}

fn band(mask: &[u8], [x, y]: [f32; 2], reason: OutOfReach) -> Option<Band> {
    match reason {
        OutOfReach::Land if near_sea(mask, [x.into(), y.into()]) => Some(Band::Shallows),
        OutOfReach::Distant | OutOfReach::Below => {
            let water = mask[(y * 192. / 720.) as usize * 320 + (x / 4.) as usize] == 1;
            let distance = (x - 640.).hypot(y - 420.);
            if !water {
                None
            } else if reason == OutOfReach::Distant && distance <= 515. {
                Some(Band::Farther)
            } else if reason == OutOfReach::Below && y <= 480. && distance <= 445. {
                Some(Band::Below)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[derive(Default, Clone, Copy)]
pub(super) enum Stage {
    #[default]
    Unseen,
    First(Band),
    Repeated(Band),
    Reachable,
}

#[derive(Default, Serialize)]
pub(super) struct Passes {
    shallow_passes: u64,
    shallow_entered: u64,
    farther_passes: u64,
    farther_entered: u64,
    below_passes: u64,
    below_entered: u64,
    #[serde(skip)]
    pub(super) last: Option<(Sighting, Stage)>,
}

impl Passes {
    pub fn observe(&mut self, now: u64, fish: &[[f32; 2]], mask: &[u8]) {
        if fish.is_empty() {
            return;
        }
        let last = self.last.take();
        // A school or a rank change is ambiguous. Start over.
        let &[pixel @ [x, y]] = fish else { return };
        let point = [x / 1280., y / 720.];
        let stage = last
            .filter(|(s, _)| now.saturating_sub(s.at) <= 200 && s.matches(point))
            .map(|(_, stage)| stage)
            .unwrap_or_default();
        let stage = match (stage, water_target(mask, pixel)) {
            (Stage::Reachable, _) => Stage::Reachable,
            (Stage::Repeated(which), Ok(_)) => {
                match which {
                    Band::Shallows => self.shallow_entered += 1,
                    Band::Farther => self.farther_entered += 1,
                    Band::Below => self.below_entered += 1,
                }
                Stage::Reachable
            }
            (_, Ok(_)) => Stage::Reachable,
            (_, Err(OutOfReach::Invalid)) => return,
            (Stage::Repeated(_), Err(_)) => stage,
            (_, Err(reason)) => match band(mask, pixel, reason) {
                None => Stage::Unseen,
                Some(which) if matches!(stage,Stage::First(prior) if prior==which) => {
                    match which {
                        Band::Shallows => self.shallow_passes += 1,
                        Band::Farther => self.farther_passes += 1,
                        Band::Below => self.below_passes += 1,
                    }
                    Stage::Repeated(which)
                }
                Some(which) => Stage::First(which),
            },
        };
        self.last = Some((Sighting { at: now, point }, stage));
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_a_repeat_once_and_follow_it_into_reach() {
        let sea = vec![1; petit_hud::AREA];
        let mut p = Passes::default();
        for (i, x) in [110., 140., 170., 197., 220., 180., 166., 190., 219.]
            .into_iter()
            .enumerate()
        {
            p.observe(33 * i as u64, &[[x, 380.]], &sea);
        }
        assert_eq!((p.farther_passes, p.farther_entered), (1, 1));
        p.observe(600, &[[170., 380.]], &sea);
        p.observe(650, &[], &sea);
        p.observe(800, &[[157., 380.]], &sea);
        p.observe(1001, &[[270., 380.]], &sea);
        assert_eq!((p.farther_passes, p.farther_entered), (2, 1));
    }

    #[test]
    fn only_consider_one_relaxed_rule_at_a_time() {
        let mut sea = vec![0; petit_hud::AREA];
        for row in sea.as_chunks_mut::<320>().0 {
            row[..160].fill(1);
        }
        let mut p = Passes::default();
        for (i, x) in [690., 689., 652., 646., 636.].into_iter().enumerate() {
            p.observe(i as u64 * 40, &[[x, 240.]], &sea);
        }
        assert_eq!((p.shallow_passes, p.shallow_entered), (1, 1));
        for (i, x) in [645., 650., 600., 598.].into_iter().enumerate() {
            p.observe(700 + i as u64 * 40, &[[x, 465.]], &sea);
        }
        p.observe(900, &[[596., 395.], [505., 392.]], &sea);
        p.observe(935, &[[596., 395.]], &sea);
        assert_eq!((p.below_passes, p.below_entered), (1, 0));
        assert_eq!(p.shallow_passes, 1);
    }

    #[test]
    fn isolated_flashes_and_different_sightings_do_not_form_a_pass() {
        let sea = vec![1; petit_hud::AREA];
        let mut p = Passes::default();
        for (i, x) in [150., 1130., 150., 1130.].into_iter().enumerate() {
            p.observe(i as u64 * 36, &[[x, 350.]], &sea);
        }
        p.observe(190, &[[1125., 400.]], &[]);
        p.observe(220, &[[1130., 350.]], &sea);
        assert_eq!(p.farther_passes, 0);
    }
}
