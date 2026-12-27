//! Gold hook detection in a desktop BGR capture. Search rectangles and
//! template peaks are local to the requested crop, including clipped edges.
mod correlation;

use correlation::{Pattern, Surface};
use petit_flower::components;

pub const BITE_SCALES: [f64; 8] = [0.72, 0.8, 0.88, 0.96, 1., 1.08, 1.18, 1.30];
pub const BITE_CC_THRESHOLD: f64 = 0.78;
pub const BITE_SQ_THRESHOLD: f64 = 0.70;

/// Desktop reference rectangle (left, top, width, height).
pub const BITE_SEARCH_ROI: [usize; 4] = [80, 40, 1120, 620];

/// One cast. Recheck the original area on the first local miss and at
/// least every 200 ms thereafter, timed from capture, even if the float
/// has since been re-anchored.
#[derive(Default)]
pub struct BiteProbe {
    next_full: f64,
}

impl BiteProbe {
    pub fn local(center: [i32; 2]) -> Option<[usize; 4]> {
        let [x, y] = center.map(|v| v as usize);
        let [left, top, w, h] = BITE_SEARCH_ROI;
        if !(left..left + w).contains(&x) || !(top..top + h).contains(&y) {
            return None;
        }
        // The hook is above the float.
        let x0 = left.max(x.saturating_sub(120));
        let y0 = top.max(y.saturating_sub(160));
        Some([
            x0,
            y0,
            (left + w).min(x + 120) - x0,
            (top + h).min(y + 80) - y0,
        ])
    }

    /// Call after a local miss, or on every frame without a usable target.
    pub fn check_full(&mut self, sampled_at: f64, tried_local: bool) -> bool {
        if tried_local && sampled_at < self.next_full {
            return false;
        }
        self.next_full = sampled_at + 0.2;
        true
    }
}

/// Multiscale hook patterns in source order. Templates follow the host's
/// aspect ratio and interpolation, then both hosts use identical scoring.
#[derive(Default)]
pub struct BiteIcons {
    levels: Vec<(Pattern, Pattern)>,
    extent: usize,
}

#[derive(Debug)]
pub struct BiteHit {
    pub scale: f64,
    pub cc_score: f64,
    pub sq_score: f64,
    /// Left, top, width and height, relative to the matching patch.
    pub bounds: [usize; 4],
}

impl BiteIcons {
    pub fn add(
        &mut self,
        full: &[u8],
        full_width: usize,
        half: &[u8],
        half_width: usize,
    ) -> Option<()> {
        if self.levels.len() == BITE_SCALES.len() {
            return None;
        }
        let full = Pattern::new(full, full_width)?;
        let half = Pattern::new(half, half_width)?;
        self.extent = self.extent.max(full.width).max(full.height);
        self.levels.push((full, half));
        Some(())
    }

    /// Full-resolution corners within the search area, right and bottom exclusive.
    pub fn windows(
        &self,
        half_bgr: Vec<u8>,
        width: usize,
        height: usize,
    ) -> Option<Vec<[usize; 4]>> {
        let search = BiteSearch::new(width, height, self.extent)?;
        Some(match search.windows(&half_bgr)? {
            BiteWindows::Direct(boxes) => boxes,
            BiteWindows::Pyramid => {
                let surface = Surface::new(half_bgr, width / 2)?;
                let peaks = self
                    .levels
                    .iter()
                    .filter_map(|(_, small)| {
                        let peak = surface.peak(small)?;
                        Some((peak.cc, peak.x, peak.y))
                    })
                    .collect();
                search.refine(peaks)
            }
        })
    }

    pub fn best(&self, bgr: Vec<u8>, width: usize) -> Option<BiteHit> {
        let surface = Surface::new(bgr, width)?;
        let mut best = None::<BiteHit>;
        for (&scale, (pattern, _)) in BITE_SCALES.iter().zip(&self.levels) {
            let Some(peak) = surface.peak(pattern) else {
                continue;
            };
            if peak.cc >= BITE_CC_THRESHOLD
                && peak.similarity >= BITE_SQ_THRESHOLD
                && best.as_ref().is_none_or(|hit| peak.cc > hit.cc_score)
            {
                best = Some(BiteHit {
                    scale,
                    cc_score: peak.cc,
                    sq_score: peak.similarity,
                    bounds: [peak.x, peak.y, pattern.width, pattern.height],
                });
            }
        }
        best
    }
}

/// Either match each half-open full-resolution box or find the best
/// half-resolution template peaks before refining just those boxes.
#[derive(Debug, PartialEq)]
pub enum BiteWindows {
    Direct(Vec<[usize; 4]>),
    Pyramid,
}

#[derive(Clone, Copy)]
pub struct BiteSearch {
    width: usize,
    height: usize,
    icon: usize,
}

impl BiteSearch {
    pub fn new(width: usize, height: usize, icon: usize) -> Option<Self> {
        ((16..=4096).contains(&width)
            && (16..=4096).contains(&height)
            && (1..=4096).contains(&icon))
        .then_some(Self {
            width,
            height,
            icon,
        })
    }

    /// A single INTER_AREA downsample serves both the color filter and pyramid.
    pub fn windows(self, half_bgr: &[u8]) -> Option<BiteWindows> {
        let (w, h) = (self.width / 2, self.height / 2);
        if half_bgr.len() != w * h * 3 {
            return None;
        }
        let mask: Vec<_> = half_bgr
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[b, g, r]| {
                r >= 200 && g >= 150 && r.saturating_sub(b) >= 65 && g.saturating_sub(b) >= 35
            })
            .collect();
        if mask.iter().filter(|&&v| v).take(8).count() < 8 {
            return Some(BiteWindows::Direct(vec![]));
        }
        let mut expanded = dilate(&mask, w, h);
        let scale_x = self.width as f64 / w as f64;
        let scale_y = self.height as f64 / h as f64;
        let pad = self.icon + 12;
        let mut boxes = Vec::new();
        for region in components(&mut expanded, w) {
            let x = region.x;
            let y = region.y;
            let n = (y..y + region.height)
                .flat_map(|r| &mask[r * w + x..r * w + x + region.width])
                .filter(|&&p| p)
                .take(8)
                .count();
            if n >= 8 {
                boxes.push([
                    ((x as f64 * scale_x) as usize).saturating_sub(pad),
                    ((y as f64 * scale_y) as usize).saturating_sub(pad),
                    self.width
                        .min(((x + region.width) as f64 * scale_x) as usize + 1 + pad),
                    self.height
                        .min(((y + region.height) as f64 * scale_y) as usize + 1 + pad),
                ]);
            }
        }
        boxes.sort_unstable();
        let mut merged: Vec<[usize; 4]> = Vec::new();
        for [x, y, r, b] in boxes {
            if let Some(a) = merged
                .iter_mut()
                .find(|a| x <= a[2] && r >= a[0] && y <= a[3] && b >= a[1])
            {
                *a = [a[0].min(x), a[1].min(y), a[2].max(r), a[3].max(b)];
            } else {
                merged.push([x, y, r, b]);
                if merged.len() > 10 {
                    return Some(BiteWindows::Pyramid);
                }
            }
        }
        let area = merged
            .iter()
            .map(|[x, y, r, b]| (r - x) * (b - y))
            .sum::<usize>();
        Some(if area > self.width * self.height / 5 {
            BiteWindows::Pyramid
        } else {
            BiteWindows::Direct(merged)
        })
    }

    /// Supply one best normalized CCOEFF match per scale on the half image.
    pub fn refine(self, mut peaks: Vec<(f64, usize, usize)>) -> Vec<[usize; 4]> {
        peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
        let factor =
            |v, len| (v as f64 * (len as f64 / (len / 2) as f64)).round_ties_even() as usize;
        let mut chosen: Vec<(usize, usize)> = Vec::with_capacity(4);
        for (score, x, y) in peaks {
            if !(score >= BITE_CC_THRESHOLD - 0.16 && x < self.width / 2 && y < self.height / 2) {
                continue;
            }
            let x = factor(x, self.width);
            let y = factor(y, self.height);
            if chosen
                .iter()
                .all(|&(a, b)| x.abs_diff(a) > 24 || y.abs_diff(b) > 24)
            {
                chosen.push((x, y));
                if chosen.len() == 4 {
                    break;
                }
            }
        }
        let pad = self.icon + 12;
        chosen
            .into_iter()
            .map(|(x, y)| {
                [
                    x.saturating_sub(pad),
                    y.saturating_sub(pad),
                    self.width.min(x + self.icon + pad),
                    self.height.min(y + self.icon + pad),
                ]
            })
            .collect()
    }
}

// OpenCV's 15x15 elliptical kernel. Paint each horizontal run once per
// kernel row. This keeps solid sunset backgrounds linear in pixel count.
fn dilate(mask: &[bool], width: usize, height: usize) -> Vec<bool> {
    const HALF: [usize; 8] = [7, 7, 7, 6, 6, 5, 4, 0];
    let mut out = vec![false; mask.len()];
    for (y, row) in mask.chunks_exact(width).enumerate() {
        let mut x = 0;
        while let Some(i) = row[x..].iter().position(|&v| v) {
            let left = x + i;
            x = left + row[left..].iter().take_while(|&&v| v).count();
            for r in y.saturating_sub(7)..=(y + 7).min(height - 1) {
                let radius = HALF[r.abs_diff(y)];
                out[r * width + left.saturating_sub(radius)..r * width + width.min(x + radius)]
                    .fill(true);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pond_target_is_optional_and_cannot_hide_a_hook_outside_the_patch() {
        assert_eq!(BiteProbe::local([80, 40]), Some([80, 40, 120, 80]));
        assert_eq!(BiteProbe::local([1199, 659]), Some([1079, 499, 121, 161]));
        assert_eq!(BiteProbe::local([1200, 410]), None);
        assert_eq!(BiteProbe::local([-1, 170]), None);
        let mut probe = BiteProbe::default();
        assert!(probe.check_full(1., true));
        assert!(!probe.check_full(1.08, true));
        assert!(probe.check_full(1.20, true));
        assert!(probe.check_full(1.23, false));
        assert!(probe.check_full(1.26, false));
    }

    #[test]
    fn small_glints_do_not_expand_into_candidates_and_close_boxes_merge() {
        let s = BiteSearch::new(1120, 620, 29).unwrap();
        let mut frame = vec![[0; 3]; 560 * 310];
        let gold = [98, 200, 233];
        frame[10..17].fill(gold);
        frame[100..108].fill(gold);
        frame[147..158].fill(gold);
        assert_eq!(
            s.windows(frame.as_flattened()),
            Some(BiteWindows::Direct(vec![[145, 0, 372, 58]]))
        );
        frame.fill(gold);
        assert_eq!(s.windows(frame.as_flattened()), Some(BiteWindows::Pyramid));
    }

    #[test]
    fn peaks_are_ranked_before_suppression_and_clipped_in_the_original_crop() {
        let s = BiteSearch::new(239, 199, 29).unwrap();
        let peaks = vec![(0.8, 11, 20), (0.92, 2, 9), (0.6, 51, 65), (0.7, 101, 82)];
        assert_eq!(s.refine(peaks), vec![[0, 0, 74, 88], [162, 124, 239, 199]]);
    }
}
