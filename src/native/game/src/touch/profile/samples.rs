//! One opt-in pair of small crops between casts. Reuse the camera frames,
//! never take another screenshot or put pixels in the ordinary JSON profile.
use super::{
    Search, Session, Sighting,
    passes::{Band, Stage},
};

const W: usize = 112;
const H: usize = 80;
const N: usize = W * H;
const HEADER: usize = 5;
const CAP: usize = HEADER + 2 * N;

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Lost,
    Shallow,
    Distant,
    Below,
}

#[derive(Default)]
pub(super) struct Samples {
    first: Option<Sighting>,
    ready: Option<Case>,
    counts: [u8; 4],
    pair: Vec<u32>,
}

fn center(s: Sighting) -> [usize; 2] {
    [
        128 + (s.point[0] * 1024.) as usize,
        (s.point[1] * 576.) as usize,
    ]
}

// Only fish in the water search rectangle qualify. Keeping the crop
// entirely above the bottom HUD also excludes the account number.
fn crop(pixels: &[u8], s: Sighting, out: &mut [u32]) -> bool {
    let [x, y] = center(s);
    if pixels.len() != 1280 * 576 * 4 || !(128..1152).contains(&x) || !(71..=385).contains(&y) {
        return false;
    }
    let top = (y - H / 2) * 1280 + x - W / 2;
    for (src, dst) in pixels[4 * top..]
        .chunks(1280 * 4)
        .zip(out.as_chunks_mut::<W>().0)
    {
        for (pixel, data) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
            *pixel = u32::from_le_bytes(*data) | 0xff000000;
        }
    }
    true
}

impl Samples {
    // A failed approach uses the last visible center on both frames. For
    // rejected passes center each crop on that frame's own detection.
    fn start(&mut self, s: Sighting, pixels: &[u8]) {
        self.pair.resize(CAP, 0);
        self.first = crop(pixels, s, &mut self.pair[HEADER..HEADER + N]).then_some(s);
    }
    fn finish(&mut self, case: Case, s: Sighting, pixels: &[u8]) {
        let Some(first) = self.first.take() else {
            return;
        };
        let dt = s.at.saturating_sub(first.at);
        if self.counts[case as usize] >= 12 || dt == 0 || dt > 600 || !first.matches(s.point) {
            return;
        }
        if !crop(pixels, s, &mut self.pair[HEADER + N..]) {
            return;
        }
        let [x, y] = center(first);
        let [u, v] = center(s);
        self.pair[..HEADER].copy_from_slice(&[x as u32, y as u32, u as u32, v as u32, dt as u32]);
        self.ready = Some(case);
    }
}

impl Session {
    pub(in super::super) fn sample_scan(&mut self, now: u64, pixels: &[u8]) {
        let Some(Search {
            samples: Some(samples),
            patrol,
            missing,
            ..
        }) = &mut self.profile
        else {
            return;
        };
        if samples.ready.is_some() || samples.counts.iter().all(|&n| n == 12) {
            return;
        }
        if let Some(approach) = &self.approach {
            if approach.last.at == now && samples.counts[Case::Lost as usize] < 12 {
                samples.start(approach.last, pixels);
            }
            return;
        }
        if let Some(last) = missing
            && samples.first.is_some_and(|f| f.at == last.at)
        {
            samples.finish(Case::Lost, Sighting { at: now, ..*last }, pixels);
            return;
        }
        let Some((s, stage)) = patrol.passes.last.filter(|(s, _)| s.at == now) else {
            return;
        };
        match stage {
            Stage::First(_) => samples.start(s, pixels),
            Stage::Repeated(band) => {
                let case = match band {
                    Band::Shallows => Case::Shallow,
                    Band::Farther => Case::Distant,
                    Band::Below => Case::Below,
                };
                samples.finish(case, s, pixels);
            }
            _ => samples.first = None,
        }
    }

    /// Enable local diagnostic crops on the first call. One consumer reads
    /// at most one pair per cast, twelve pairs per reason per session.
    pub fn take_search_sample(&mut self, out: &mut [u32]) -> Option<u32> {
        let out = out.get_mut(..CAP)?;
        let samples = self
            .profile
            .get_or_insert_default()
            .samples
            .get_or_insert_default();
        let Some(case) = samples.ready.take() else {
            return Some(0);
        };
        out.copy_from_slice(&samples.pair);
        samples.counts[case as usize] += 1;
        Some(case as u32 + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_task::Run;

    #[test]
    fn capture_only_the_last_sighting_and_the_first_failed_recheck() {
        let mut session = Session::continuous(Run::island());
        let mut out = vec![0; CAP];
        assert_eq!(session.take_search_sample(&mut out), Some(0));
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 81].fill(1);
        for (t, color, fish) in [
            (0, 0, false),
            (50, 1, true),
            (90, 2, true),
            (130, 3, false),
            (260, 4, false),
        ] {
            let pixels = vec![color; 1280 * 576 * 4];
            let centers: &[[f32; 2]] = if fish { &[[880., 247.]] } else { &[] };
            let cmd = session.scan(t, true, &pixels, &mask, centers).unwrap();
            session.input(cmd);
        }
        assert_eq!(session.take_search_sample(&mut out[..5]), None);
        assert_eq!(session.take_search_sample(&mut out), Some(1));
        assert_eq!(&out[..HEADER], &[832, 197, 832, 197, 170]);
        assert!(out[HEADER..HEADER + N].iter().all(|&c| c == 0xff020202));
        assert!(out[HEADER + N..].iter().all(|&c| c == 0xff040404));
        assert_eq!(session.take_search_sample(&mut out), Some(0));
    }

    #[test]
    fn repeated_far_passes_sample_once_per_track_and_stop_at_the_budget() {
        let mut session = Session::continuous(Run::island());
        let mut out = vec![0; CAP];
        assert_eq!(session.take_search_sample(&mut out), Some(0));
        let pixels = vec![0; 1280 * 576 * 4];
        let mask = vec![1; 320 * 192];
        for i in 0..15 {
            for (dt, x) in [(0, 185.), (60, 200.), (80, 201.)] {
                let now = i * 400 + dt;
                session
                    .profile
                    .as_mut()
                    .unwrap()
                    .patrol
                    .passes
                    .observe(now, &[[x, 230.]], &mask);
                session.sample_scan(now, &pixels);
                let code = if dt == 60 && i < 12 { 3 } else { 0 };
                assert_eq!(session.take_search_sample(&mut out), Some(code));
            }
        }
    }
}
