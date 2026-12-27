//! Desktop tool indicators. Operate on the mapped HUD crop so both hosts
//! use the same pixels and rules even on ultrawide captures.
use crate::{
    bgr_to_hsv,
    correlation::{Pattern, Surface},
    morphology::ellipse,
};

pub const TOOL_TAB_ROI: [usize; 4] = [1160, 535, 110, 95];
pub const TOOL_TAB_BOTTOM: usize = 660;
pub const TOOL_TAB_CC_THRESHOLD: f64 = 0.75;
pub const TOOL_TAB_SQ_THRESHOLD: f64 = 0.75;

pub struct ToolTab {
    full: Pattern,
    caps: Vec<Pattern>,
}

impl ToolTab {
    /// The top twelve rows contain part of the equipped tool and vary
    /// between tools. Supply linear resizes for the keycap alone.
    pub fn new(full: &[u8], width: usize, small: &[u8], large: &[u8]) -> Option<Self> {
        let pattern = Pattern::new(full, width)?;
        let mut caps = Vec::new();
        if let Some(cap) = full.get(12 * width * 3..) {
            for glyph in [cap, small, large] {
                if let Some(pattern) = Pattern::new(glyph, width) {
                    caps.push(pattern);
                }
            }
        }
        Some(Self {
            full: pattern,
            caps,
        })
    }

    /// Crop includes the full badge ROI and the extra vertical slack for
    /// tools which push the keycap down. Only the cap uses the lower rows.
    pub fn scores(
        &self,
        bgr: Vec<u8>,
        width: usize,
        full_rows: usize,
        key_rows: usize,
    ) -> (f64, f64) {
        let Some(surface) = Surface::new(bgr, width) else {
            return (0., 0.);
        };
        let full = surface.scores(&self.full, full_rows);
        if Self::visible(full) {
            return full;
        }
        for cap in &self.caps {
            let (cc, sq) = surface.scores(cap, key_rows);
            if cc >= 0.82 && sq >= 0.85 {
                return (cc, sq);
            }
        }
        full
    }

    pub fn visible((cc, sq): (f64, f64)) -> bool {
        cc >= TOOL_TAB_CC_THRESHOLD && sq >= TOOL_TAB_SQ_THRESHOLD
    }
}

pub const ROD_ACTION_ROI: [usize; 4] = [1104, 598, 108, 114];
pub const ROD_ACTION_ACTIVE_ROI: [usize; 4] = [1176, 598, 90, 114];
pub const ROD_ACTION_SCALES: [f64; 4] = [1., 0.95, 0.90, 0.85];
pub const ROD_ACTION_CC_THRESHOLD: f64 = 0.62;
pub const DIM_ROD_MIN_BRIGHTNESS: u8 = 170;
pub const DIM_ROD_CC_THRESHOLD: f64 = 0.8;
pub const ASSIST_DIM_ROD_BITE_CC_THRESHOLD: f64 = 0.90;
pub const ASSIST_DIM_ROD_BITE_SQ_THRESHOLD: f64 = 0.92;

#[derive(Default)]
pub struct RodGlyphs(Vec<Pattern<1>>);

impl RodGlyphs {
    pub fn add(&mut self, gray: &[u8], width: usize) -> Option<()> {
        if self.0.len() >= ROD_ACTION_SCALES.len() {
            return None;
        }
        self.0.push(Pattern::new(gray, width)?);
        Some(())
    }

    fn correlate(&self, mask: Vec<u8>, width: usize, count: usize) -> f64 {
        if count < 80 {
            return 0.;
        }
        let Some(surface) = Surface::new(mask, width) else {
            return 0.;
        };
        self.0
            .iter()
            .filter_map(|level| surface.peak(level).map(|p| p.cc))
            .fold(0., f64::max)
    }

    /// The icon is a white stroke. Snow can fill the mask, so retry with
    /// brighter highlights, then use a 9x9 white top hat for local contrast.
    pub fn score(&self, bgr: &[u8], width: usize, min_brightness: u8) -> f64 {
        if !(1..=4096).contains(&width)
            || bgr.is_empty()
            || !bgr.len().is_multiple_of(3 * width)
            || bgr.len() / (3 * width) > 4096
            || self.0.is_empty()
        {
            return 0.;
        }
        let pixels = bgr.as_chunks::<3>().0;
        let mut saturation = Vec::with_capacity(pixels.len());
        let mut value = Vec::with_capacity(pixels.len());
        let mut white = Vec::with_capacity(pixels.len());
        for &pixel in pixels {
            let [_, s, v] = bgr_to_hsv(pixel);
            saturation.push(s);
            value.push(v);
            white.push(if v >= min_brightness && s <= 60 {
                255
            } else {
                0
            });
        }
        let count = |mask: &[u8]| mask.iter().filter(|&&v| v != 0).count();
        let n = count(&white);
        let mut best = self.correlate(white, width, n);
        if best >= ROD_ACTION_CC_THRESHOLD || n * 100 < pixels.len() * 14 {
            return best;
        }
        let high = (u16::from(min_brightness) + 30).max(225);
        let highlights: Vec<_> = value
            .iter()
            .zip(&saturation)
            .map(|(&v, &s)| {
                if u16::from(v) >= high && s <= 55 {
                    255
                } else {
                    0
                }
            })
            .collect();
        let n = count(&highlights);
        best = best.max(self.correlate(highlights, width, n));
        if best < ROD_ACTION_CC_THRESHOLD {
            let mut eroded = vec![0; pixels.len()];
            let mut opened = vec![0; pixels.len()];
            let mut row = vec![0; width];
            let radii = &[4, 4, 3, 3, 0];
            ellipse::<true>(&value, &mut eroded, &mut row, radii);
            ellipse::<false>(&eroded, &mut opened, &mut row, radii);
            for ((pixel, v), s) in opened.iter_mut().zip(value).zip(saturation) {
                *pixel = if v.saturating_sub(*pixel) >= 12 && v >= min_brightness && s <= 65 {
                    255
                } else {
                    0
                };
            }
            let n = count(&opened);
            best = best.max(self.correlate(opened, width, n));
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keycap_can_move_below_the_full_search_without_accepting_another_tool_rim() {
        let icon: Vec<_> = (0..24 * 16 * 3)
            .map(|i| ((i * 71 + i / 9) % 255) as u8)
            .collect();
        let tab = ToolTab::new(&icon, 16, &[], &[]).unwrap();
        let mut crop = vec![0; 75 * 16 * 3];
        crop[60 * 16 * 3..72 * 16 * 3].copy_from_slice(&icon[12 * 16 * 3..]);
        assert!(ToolTab::visible(tab.scores(crop.clone(), 16, 40, 75)));
        assert!(!ToolTab::visible(tab.scores(crop, 16, 40, 60)));
    }

    #[test]
    fn snow_and_highlights_can_both_be_brighter_than_the_white_cutoff() {
        let mut tpl = vec![0; 32 * 30];
        for y in 0..30 {
            tpl[y * 32 + 1..y * 32 + 5].fill(255);
        }
        let mut rod = RodGlyphs::default();
        rod.add(&tpl, 32).unwrap();
        let frame = |ground: u8, ink: u8| {
            tpl.iter()
                .flat_map(|v| [if *v != 0 { ink } else { ground }; 3])
                .collect::<Vec<_>>()
        };
        for (ground, ink) in [(150, 250), (204, 250), (225, 239)] {
            assert!(rod.score(&frame(ground, ink), 32, 195) > 0.99);
        }
        let dim = frame(90, 180);
        assert_eq!(rod.score(&dim, 32, 195), 0.);
        assert!(rod.score(&dim, 32, DIM_ROD_MIN_BRIGHTNESS) > DIM_ROD_CC_THRESHOLD);
        assert_eq!(rod.score(&frame(240, 240), 32, 195), 0.);
    }
}
