//! The desktop hook icon is multi-scale. Keep the templates for the run and
//! reuse the same downsample for both candidate selection and coarse matching.
use crate::actions::cv::{Cv, AREA};
use petit_hud::{
    BiteSearch, BiteWindows, BITE_CC_THRESHOLD, BITE_SCALES, BITE_SEARCH_ROI, BITE_SQ_THRESHOLD,
};
use std::path::Path;

type Region = [usize; 4];

struct Image {
    bgr: Vec<u8>,
    width: usize,
    height: usize,
}

impl Image {
    fn crop(pixels: &[u8], stride: usize, [x, y, w, h]: Region) -> Self {
        let mut bgr = Vec::with_capacity(w * h * 3);
        for row in pixels.chunks_exact(stride * 3).skip(y).take(h) {
            bgr.extend_from_slice(&row[x * 3..(x + w) * 3]);
        }
        Self {
            bgr,
            width: w,
            height: h,
        }
    }

    fn resize(&self, cv: &Cv, width: usize, height: usize, method: i32) -> Self {
        let bgr = cv.resize(&self.bgr, self.width, 3, (width, height), method);
        Self { bgr, width, height }
    }

    fn peak(&self, cv: &Cv, icon: &Self) -> Option<(f64, usize, usize)> {
        (self.width >= icon.width && self.height >= icon.height)
            .then(|| cv.best(&self.bgr, self.width, &icon.bgr, icon.width, 3))
    }

    /// 1 - TM_SQDIFF_NORMED on a single patch. Avoid a second full score map.
    fn similarity(&self, x: usize, y: usize, icon: &Self) -> f64 {
        let (mut err, mut a, mut b) = (0u64, 0u64, 0u64);
        let rows = self.bgr.chunks_exact(3 * self.width).skip(y);
        for (row, tpl) in rows.zip(icon.bgr.chunks_exact(3 * icon.width)) {
            for (&u, &v) in row[3 * x..].iter().zip(tpl) {
                let (u, v) = (u64::from(u), u64::from(v));
                err += u.abs_diff(v).pow(2);
                a += u * u;
                b += v * v;
            }
        }
        if a == 0 || b == 0 {
            return 0.;
        }
        1. - err as f64 / (a as f64 * b as f64).sqrt()
    }
}

struct Icon {
    full: Image,
    half: Image,
}

pub(in crate::actions) struct BiteDetector {
    cv: Cv,
    icons: Vec<Icon>,
    extent: usize,
}

#[derive(Debug)]
struct Hit {
    score: f64,
    bounds: Region,
}

impl BiteDetector {
    pub(in crate::actions) fn load(horizontal: f64) -> Option<Self> {
        Self::open(
            Path::new("resource/image/fishing/bite_icon.png"),
            horizontal,
        )
    }

    fn open(path: &Path, horizontal: f64) -> Option<Self> {
        let cv = Cv::load()?;
        let img = image::open(path).ok()?.into_rgb8();
        let (w, h) = img.dimensions();
        if !(8..=128).contains(&w) || !(8..=128).contains(&h) || !(0.5..=1.).contains(&horizontal) {
            return None;
        }
        let mut raw = Image {
            bgr: img.into_raw(),
            width: w as usize,
            height: h as usize,
        };
        for pixel in raw.bgr.chunks_exact_mut(3) {
            pixel.swap(0, 2);
        }
        let mut extent = 0;
        let mut icons = Vec::with_capacity(BITE_SCALES.len());
        for scale in BITE_SCALES {
            let width = ((w as f64 * scale * horizontal).round_ties_even() as usize).max(8);
            let height = ((h as f64 * scale).round_ties_even() as usize).max(8);
            extent = extent.max(width).max(height);
            let method = if scale < 1. || horizontal < 1. {
                AREA
            } else {
                crate::actions::cv::CUBIC
            };
            let full = raw.resize(&cv, width, height, method);
            let half_size = |v: usize| ((v as f64 * 0.5).round_ties_even() as usize).max(5);
            let half = full.resize(&cv, half_size(width), half_size(height), AREA);
            icons.push(Icon { full, half });
        }
        Some(Self { cv, icons, extent })
    }

    fn detect(&self, pixels: &[u8], [left, top, w, h]: Region) -> Option<Hit> {
        if pixels.len() != 1280 * 720 * 3 || left + w > 1280 || top + h > 720 {
            return None;
        }
        let search = BiteSearch::new(w, h, self.extent)?;
        let crop = Image::crop(pixels, 1280, [left, top, w, h]);
        let half = crop.resize(&self.cv, w / 2, h / 2, AREA);
        let windows = match search.windows(&half.bgr)? {
            BiteWindows::Direct(boxes) => boxes,
            BiteWindows::Pyramid => search.refine(
                self.icons
                    .iter()
                    .filter_map(|icon| half.peak(&self.cv, &icon.half))
                    .collect(),
            ),
        };
        let mut best = None::<Hit>;
        for [x, y, r, b] in windows {
            let patch = Image::crop(&crop.bgr, w, [x, y, r - x, b - y]);
            for Icon { full, .. } in &self.icons {
                let Some((score, u, v)) = patch.peak(&self.cv, full) else {
                    continue;
                };
                if score >= BITE_CC_THRESHOLD
                    && best.as_ref().is_none_or(|h| score > h.score)
                    && patch.similarity(u, v, full) >= BITE_SQ_THRESHOLD
                {
                    best = Some(Hit {
                        score,
                        bounds: [left + x + u, top + y + v, full.width, full.height],
                    });
                }
            }
        }
        best
    }

    pub(in crate::actions) fn find(&self, pixels: &[u8]) -> Option<Region> {
        self.detect(pixels, BITE_SEARCH_ROI).map(|h| h.bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_hud::BiteProbe;
    use std::time::Instant;

    fn detector(horizontal: f64) -> BiteDetector {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../resource/image/fishing/bite_icon.png");
        BiteDetector::open(&path, horizontal).unwrap()
    }

    #[test]
    #[ignore = "requires MAAFW_BINARY_PATH containing the packaged OpenCV runtime"]
    fn compact_hook_above_the_float_on_a_wide_display() {
        let detector = detector(0.75);
        let small = &detector.icons[0].full;
        let mut frame = vec![0; 1280 * 720 * 3];
        assert!(detector.find(&frame).is_none());
        for (i, row) in small.bgr.chunks_exact(small.width * 3).enumerate() {
            let at = 3 * ((240 + i) * 1280 + 640);
            frame[at..at + row.len()].copy_from_slice(row);
        }
        assert_eq!(
            detector.find(&frame),
            Some([640, 240, small.width, small.height])
        );
    }

    #[test]
    #[ignore = "requires MAAPETIT_BITE_REPLAY with desktop frames and reference detections"]
    fn replay_bites() {
        let path = std::path::PathBuf::from(std::env::var_os("MAAPETIT_BITE_REPLAY").unwrap());
        type Expected = (f64, Region, f64, f64);
        type Case = (f64, u8, f64, i32, i32, Option<Expected>, Option<Expected>);
        let cases: Vec<Case> =
            serde_json::from_slice(&std::fs::read(path.join("expect.json")).unwrap()).unwrap();
        let mut last = None;
        let mut count = [0; 5];
        let mut cost = [[0u128; 2]; 5];
        for (i, (hs, pattern, _, x, y, full, local)) in cases.into_iter().enumerate() {
            let frame = std::fs::read(path.join(format!("{i}.bgr"))).unwrap();
            if !last.as_ref().is_some_and(|&(scale, _)| scale == hs) {
                last = Some((hs, detector(hs)));
            }
            let engine = &last.as_ref().unwrap().1;
            let q = BiteProbe::local([x + 10, y + 45]).unwrap();
            let group = pattern as usize;
            count[group] += 1;
            for (k, (area, want)) in [(BITE_SEARCH_ROI, full), (q, local)]
                .into_iter()
                .enumerate()
            {
                let start = Instant::now();
                let found = engine.detect(&frame, area).or_else(|| {
                    (k == 1)
                        .then(|| engine.detect(&frame, BITE_SEARCH_ROI))
                        .flatten()
                });
                cost[group][k] += start.elapsed().as_micros();
                assert_eq!(found.map(|h| h.bounds), want.map(|h| h.1), "{i}/{k}");
            }
        }
        eprintln!("groups={count:?} full/local-us={cost:?}");
    }
}
