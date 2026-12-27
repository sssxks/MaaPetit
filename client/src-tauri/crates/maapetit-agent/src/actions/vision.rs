#[cfg(windows)]
mod original;

use super::input::Session;
use maa_framework::{
    buffer::MaaImageBuffer,
    common::{RecognitionDetail, Rect},
    sys,
};
use serde::{Deserialize, Serialize};

/// A fresh controller capture. Keep Maa's BGR buffer alive while observers borrow it.
pub(super) struct Frame<'a> {
    session: &'a Session<'a>,
    image: MaaImageBuffer,
}

impl Session<'_> {
    pub(super) fn frame_bgr(&self, pixels: &[u8], width: i32, height: i32) -> Option<Frame<'_>> {
        if pixels.len() != width as usize * height as usize * 3 {
            return None;
        }
        let mut image = MaaImageBuffer::new().ok()?;
        image.set(pixels, width, height).ok()?;
        Some(Frame {
            session: self,
            image,
        })
    }
    pub(super) fn capture(&self) -> Option<Frame<'_>> {
        if self.stopping() {
            return None;
        }
        let controller = self.tasker.controller()?;
        // SAFETY: the controller is borrowed from the callback's live tasker.
        let job = unsafe { sys::MaaControllerPostScreencap(controller.raw()) };
        if !controller.wait(job).succeeded() || self.stopping() {
            return None;
        }
        // A failed capture must not hand back an earlier frame.
        let image = controller.cached_image().ok()?;
        const CV_8UC3: i32 = 16;
        if image.image_type() != CV_8UC3 {
            return None;
        }
        image.raw_data()?;
        Some(Frame {
            session: self,
            image,
        })
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct TextHit {
    pub(super) text: String,
    #[serde(rename = "box")]
    pub(super) rect: Rect,
    pub(super) score: f64,
}

#[derive(Deserialize)]
struct OcrResults {
    all: Vec<TextHit>,
    filtered: Vec<TextHit>,
}

impl<'a> Frame<'a> {
    pub(super) fn width(&self) -> usize {
        self.image.width() as usize
    }

    pub(super) fn height(&self) -> usize {
        self.image.height() as usize
    }

    pub(super) fn bgr(&self) -> &[u8] {
        self.image
            .raw_data()
            .expect("validated immutable BGR capture")
    }

    /// Redact before passing the image to OCR. Maa can log recognition results
    /// independently of the diagnostic files the action exports.
    pub(super) fn masked_uid(&self) -> Option<Frame<'a>> {
        let (w, h) = (self.width(), self.height());
        let bounds = maapetit_diagnostic_images::uid_mask_bounds(w as u32, h as u32).ok()?;
        self.masked(bounds.map(|v| v as usize))
    }

    pub(super) fn masked(&self, [left, top, right, bottom]: [usize; 4]) -> Option<Frame<'a>> {
        let (w, h) = (self.width(), self.height());
        if left >= right || right > w || top >= bottom || bottom > h {
            return None;
        }
        let mut pixels = self.bgr().to_vec();
        for row in pixels.chunks_exact_mut(w * 3).take(bottom).skip(top) {
            row[left * 3..right * 3].fill(0);
        }
        let mut image = MaaImageBuffer::new().ok()?;
        image.set(&pixels, w as i32, h as i32).ok()?;
        Some(Frame {
            session: self.session,
            image,
        })
    }

    fn recognize(&self, algorithm: &str, params: impl Serialize) -> Option<RecognitionDetail> {
        if self.session.stopping() {
            return None;
        }
        let params = serde_json::to_string(&params).ok()?;
        let result = self
            .session
            .context
            .run_recognition_direct(algorithm, &params, &self.image)
            .ok()?;
        if self.session.stopping() {
            return None;
        }
        result
    }

    #[cfg(windows)]
    pub(super) fn main_detected(&self) -> Option<bool> {
        let id = self
            .session
            .context
            .run_recognition("MaaPetit_MainDetected", "{}", &self.image)
            .ok()?;
        let detail = self.session.tasker.get_recognition_detail(id).ok()?;
        Some(detail.is_some_and(|result| result.hit))
    }

    /// Coordinates are in the captured frame, including the ROI offset.
    pub(super) fn ocr(&self, roi: [i32; 4]) -> Option<Vec<TextHit>> {
        self.ocr_results(roi, false)
    }

    pub(super) fn ocr_results(&self, roi: [i32; 4], unfiltered: bool) -> Option<Vec<TextHit>> {
        #[derive(Serialize)]
        struct Query {
            roi: [i32; 4],
            expected: [&'static str; 1],
        }
        let detail = self.recognize(
            "OCR",
            Query {
                roi,
                expected: [".*"],
            },
        )?;
        let hits: OcrResults = serde_json::from_value(detail.detail).ok()?;
        Some(if unfiltered || hits.filtered.is_empty() {
            hits.all
        } else {
            hits.filtered
        })
    }

    /// Use Maa's loaded image resources and OpenCV TM_CCOEFF_NORMED.
    pub(super) fn find_template(&self, name: &str, roi: [i32; 4], threshold: f64) -> Option<Rect> {
        let detail = self.match_template(name, roi, threshold)?;
        detail.hit.then_some(detail.box_rect)
    }

    #[cfg(windows)]
    pub(super) fn find_templates(
        &self,
        name: &str,
        roi: [i32; 4],
        threshold: f64,
    ) -> Option<Vec<Rect>> {
        #[derive(Deserialize)]
        struct Hit {
            #[serde(rename = "box")]
            rect: Rect,
        }
        #[derive(Deserialize)]
        struct Matches {
            filtered: Vec<Hit>,
        }
        let detail = self.match_template(name, roi, threshold)?;
        if !detail.hit {
            return Some(Vec::new());
        }
        let hits: Matches = serde_json::from_value(detail.detail).ok()?;
        Some(hits.filtered.into_iter().map(|h| h.rect).collect())
    }

    fn match_template(
        &self,
        name: &str,
        roi: [i32; 4],
        threshold: f64,
    ) -> Option<RecognitionDetail> {
        #[derive(Serialize)]
        struct Query<'a> {
            template: &'a str,
            roi: [i32; 4],
            threshold: f64,
            method: u8,
        }
        if !(0.0..=1.0).contains(&threshold) {
            return None;
        }
        self.recognize(
            "TemplateMatch",
            Query {
                template: name,
                roi,
                threshold,
                method: 5,
            },
        )
    }
}
