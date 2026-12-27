//! Measured desktop HUD positions. Keep the inactive and shifted rod
//! distinct, since only the latter can authorize a resident hook set.
use super::BiteDetector;
use crate::actions::{
    cv::{Cv, AREA, LINEAR},
    viewport::{Anchor, View, REFERENCE},
};
use petit_hud::{
    RodGlyphs, ToolTab, ASSIST_DIM_ROD_BITE_CC_THRESHOLD, ASSIST_DIM_ROD_BITE_SQ_THRESHOLD,
    BITE_SEARCH_ROI, DIM_ROD_CC_THRESHOLD, DIM_ROD_MIN_BRIGHTNESS, ROD_ACTION_ACTIVE_ROI,
    ROD_ACTION_CC_THRESHOLD, ROD_ACTION_ROI, ROD_ACTION_SCALES, TOOL_TAB_BOTTOM, TOOL_TAB_ROI,
};
use std::path::Path;

type Region = [usize; 4];

fn hud(view: View, roi: Region) -> Region {
    view.search(roi.map(|x| x as i32), Anchor::Hud)
        .map(|x| x as usize)
}

fn crop(bgr: &[u8], [x, y, w, h]: Region) -> Vec<u8> {
    if bgr.len() != 1280 * 720 * 3 {
        return Vec::new();
    }
    let mut pixels = Vec::with_capacity(w * h * 3);
    for row in bgr.chunks_exact(1280 * 3).skip(y).take(h) {
        pixels.extend_from_slice(&row[x * 3..(x + w) * 3]);
    }
    pixels
}

pub(in crate::actions::assist) struct Rod {
    glyphs: RodGlyphs,
    idle: Region,
    active: Region,
}

impl Rod {
    pub(in crate::actions::assist) fn load() -> Option<Self> {
        Self::open(Path::new("resource/image/fishing"), &Cv::load()?, REFERENCE)
    }
    fn open(root: &Path, cv: &Cv, view: View) -> Option<Self> {
        let image = image::open(root.join("rod_action_icon.png"))
            .ok()?
            .into_luma8();
        let (w, h) = (image.width() as usize, image.height() as usize);
        let mut glyphs = RodGlyphs::default();
        for scale in ROD_ACTION_SCALES {
            let width = (w as f64 * scale * view.horizontal()).round_ties_even() as usize;
            let height = (h as f64 * scale).round_ties_even() as usize;
            let resized = cv.resize(&image, w, 1, (width, height), AREA);
            glyphs.add(&resized, width)?;
        }
        Some(Self::new(glyphs, view))
    }

    fn new(glyphs: RodGlyphs, view: View) -> Self {
        Self {
            glyphs,
            idle: hud(view, ROD_ACTION_ROI),
            active: hud(view, ROD_ACTION_ACTIVE_ROI),
        }
    }

    #[cfg(test)]
    pub(in crate::actions::assist) fn reference(image: &image::GrayImage) -> Self {
        let mut glyphs = RodGlyphs::default();
        glyphs.add(image, image.width() as usize).unwrap();
        Self::new(glyphs, REFERENCE)
    }

    fn score(&self, bgr: &[u8], roi: Region, min: u8) -> f64 {
        self.glyphs.score(&crop(bgr, roi), roi[2], min)
    }

    pub(in crate::actions::assist) fn shifted(&self, bgr: &[u8]) -> bool {
        self.score(bgr, self.active, 195) >= ROD_ACTION_CC_THRESHOLD
    }

    pub(in crate::actions::assist) fn idle(&self, bgr: &[u8]) -> bool {
        self.score(bgr, self.idle, 195) >= ROD_ACTION_CC_THRESHOLD
    }
}

pub(in crate::actions) struct Tackle {
    rod: Rod,
    badge: ToolTab,
    roi: Region,
}

impl Tackle {
    pub(in crate::actions) fn load(view: View) -> Option<Self> {
        Self::open(Path::new("resource/image/fishing"), &Cv::load()?, view)
    }

    fn open(root: &Path, cv: &Cv, view: View) -> Option<Self> {
        let rod = Rod::open(root, cv, view)?;
        let image = image::open(root.join("tool_tab.png")).ok()?.into_rgb8();
        let (w, h) = (image.width() as usize, image.height() as usize);
        let width = (w as f64 * view.horizontal()).round_ties_even() as usize;
        if h <= 12 || width == 0 {
            return None;
        }
        let mut full = cv.resize(&image, w, 3, (width, h), AREA);
        for p in full.as_chunks_mut::<3>().0 {
            p.swap(0, 2);
        }
        let resize = |scale: f64| {
            let height = ((h - 12) as f64 * scale).round_ties_even() as usize;
            cv.resize(&full[width * 12 * 3..], width, 3, (width, height), LINEAR)
        };
        let badge = ToolTab::new(&full, width, &resize(0.90), &resize(1.10))?;
        Some(Self {
            rod,
            badge,
            roi: hud(view, TOOL_TAB_ROI),
        })
    }

    fn tab_scores(&self, bgr: &[u8]) -> (f64, f64) {
        let [x, y, w, h] = self.roi;
        let cap = TOOL_TAB_BOTTOM - y;
        self.badge
            .scores(crop(bgr, [x, y, w, h.max(cap)]), w, h, cap)
    }

    pub(in crate::actions) fn tab(&self, bgr: &[u8]) -> bool {
        ToolTab::visible(self.tab_scores(bgr))
    }

    pub(in crate::actions) fn ready(&self, bgr: &[u8]) -> bool {
        self.tab(bgr) && self.equipped(bgr)
    }

    /// The dim idle silhouette is trustworthy only next to a visible Tab.
    pub(in crate::actions) fn equipped(&self, bgr: &[u8]) -> bool {
        self.rod.idle(bgr)
            || self.rod.score(bgr, self.rod.idle, DIM_ROD_MIN_BRIGHTNESS) >= DIM_ROD_CC_THRESHOLD
    }

    pub(in crate::actions) fn resting(&self, bgr: &[u8]) -> bool {
        self.tab(bgr) || self.rod.idle(bgr)
    }

    pub(in crate::actions) fn shifted(&self, bgr: &[u8]) -> bool {
        self.rod.shifted(bgr)
            || self.rod.score(bgr, self.rod.active, DIM_ROD_MIN_BRIGHTNESS) >= DIM_ROD_CC_THRESHOLD
    }

    pub(in crate::actions::assist) fn hooked(
        &self,
        bgr: &[u8],
        detector: &BiteDetector,
        fullscreen: bool,
    ) -> bool {
        if self.tab(bgr) {
            return false;
        }
        if self.rod.shifted(bgr) {
            return detector.find(bgr).is_some();
        }
        fullscreen
            && !self.rod.idle(bgr)
            && self.rod.score(bgr, self.rod.active, DIM_ROD_MIN_BRIGHTNESS)
                >= ROD_ACTION_CC_THRESHOLD
            && detector.detect(bgr, BITE_SEARCH_ROI).is_some_and(|hit| {
                hit.cc_score >= ASSIST_DIM_ROD_BITE_CC_THRESHOLD
                    && hit.sq_score >= ASSIST_DIM_ROD_BITE_SQ_THRESHOLD
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires MAAPETIT_BITE_REPLAY with the desktop tool crops and OpenCV scores"]
    fn replay_badge_and_rod_scores() {
        let path = std::path::PathBuf::from(std::env::var_os("MAAPETIT_BITE_REPLAY").unwrap());
        let reference: Vec<[f64; 6]> =
            serde_json::from_slice(&std::fs::read(path.join("rod-orig.json")).unwrap()).unwrap();
        let pixels = std::fs::read(path.join("rod-crops.bgr")).unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource/image/fishing");
        let cv = Cv::load().unwrap();
        let views = [REFERENCE, View([0, 0, 1600, 765]), View([0, 0, 1920, 810])];
        let mut frame = vec![0; 1280 * 720 * 3];
        let mut error = [0_f64; 6];
        const SIZE: usize = 185 * 180 * 3;
        assert_eq!(pixels.len(), reference.len() * SIZE);
        assert_eq!(reference.len(), 240);
        for (view, chunk) in views.into_iter().zip(
            reference
                .chunks_exact(80)
                .zip(pixels.chunks_exact(80 * SIZE)),
        ) {
            let t = Tackle::open(&root, &cv, view).unwrap();
            for (expected, crop) in chunk.0.iter().zip(chunk.1.chunks_exact(SIZE)) {
                for (row, data) in frame
                    .chunks_exact_mut(1280 * 3)
                    .skip(530)
                    .zip(crop.chunks_exact(180 * 3))
                {
                    row[1100 * 3..].copy_from_slice(data);
                }
                let (cc, sq) = t.tab_scores(&frame);
                let score = |roi, min| t.rod.score(&frame, roi, min);
                let (i, a) = (t.rod.idle, t.rod.active);
                let found = [
                    cc,
                    sq,
                    score(i, 195),
                    score(i, 170),
                    score(a, 195),
                    score(a, 170),
                ];
                let [c, s, ii, id, aa, ad] = *expected;
                assert_eq!(ToolTab::visible((cc, sq)), c >= 0.75 && s >= 0.75);
                assert_eq!(found[2] >= 0.62 || found[3] >= 0.8, ii >= 0.62 || id >= 0.8);
                assert_eq!(found[4] >= 0.62 || found[5] >= 0.8, aa >= 0.62 || ad >= 0.8);
                for k in 0..6 {
                    let diff = (expected[k] - found[k]).abs();
                    assert!(diff < 0.0003, "{view:?} {expected:?} vs {found:?}");
                    error[k] = error[k].max(diff);
                }
            }
        }
        eprintln!("max absolute error {error:?}");
    }
}
