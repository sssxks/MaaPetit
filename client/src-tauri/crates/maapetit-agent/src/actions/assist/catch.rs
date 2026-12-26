//! The game displays a different yellow prompt for each equipped tool.
use super::{jump::color, regions::regions, template::Template};
use image::{
    imageops::{resize, FilterType},
    GrayImage, Luma, RgbaImage,
};
use std::path::Path;

pub(super) struct Prompts(Vec<Template>);

impl Prompts {
    pub(super) fn load(shore: bool, bug: bool) -> Option<Self> {
        let mut templates = Vec::new();
        for (enabled, name) in [(shore, "tongs_catch_icon.png"), (bug, "bug_catch_icon.png")] {
            if !enabled {
                continue;
            }
            let path = Path::new("resource/image/exploration").join(name);
            templates.extend(Self::scaled(&image::open(path).ok()?.into_rgba8())?);
        }
        Some(Self(templates))
    }

    fn scaled(icon: &RgbaImage) -> Option<Vec<Template>> {
        [1.0, 0.90, 1.10, 0.82, 1.18]
            .into_iter()
            .map(|scale: f64| {
                let dim = |v: u32| (f64::from(v) * scale).round() as u32;
                let (w, h) = (dim(icon.width()), dim(icon.height()));
                let mut scaled = resize(icon, w, h, FilterType::CatmullRom);
                // Interpolated alpha would bring transparent background into the score.
                for (x, y, pixel) in scaled.enumerate_pixels_mut() {
                    pixel[3] = icon.get_pixel(x * icon.width() / w, y * icon.height() / h)[3];
                }
                Template::from_image(&scaled)
            })
            .collect()
    }

    pub(super) fn visible(&self, bgr: &[u8]) -> bool {
        if bgr.len() != 1280 * 720 * 3 {
            return false;
        }
        // Share one half-resolution scan for both tools.
        let mut yellow = 0;
        let mask = GrayImage::from_fn(400, 230, |x, y| {
            let [h, s, v] = color(bgr, 240 + 2 * x as usize, 100 + 2 * y as usize);
            let hit = (18..=35).contains(&h) && s >= 110 && v >= 160;
            yellow += usize::from(hit);
            Luma([u8::from(hit)])
        });
        if yellow < 55 {
            return false;
        }
        let pixels = bgr.as_chunks::<3>().0;
        regions(&mask).into_iter().any(|r| {
            let (w, h) = (r.max_x - r.min_x + 1, r.max_y - r.min_y + 1);
            if !(55..=1350).contains(&r.count)
                || !(10..=48).contains(&w)
                || !(10..=50).contains(&h)
                || !(60 * h..=145 * h).contains(&(100 * w))
            {
                return false;
            }
            let x = (r.min_x * 2).saturating_sub(12);
            let y = (r.min_y * 2).saturating_sub(12);
            let right = ((r.max_x + 1) * 2 + 12).min(800);
            let bottom = ((r.max_y + 1) * 2 + 12).min(460);
            let roi = [240 + x, 100 + y, right - x, bottom - y].map(|v| v as usize);
            self.0
                .iter()
                .any(|template| template.correlates(pixels, roi, 0.82))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn icon(data: &[u8]) -> RgbaImage {
        image::load_from_memory(data).unwrap().into_rgba8()
    }
    fn screen(image: &RgbaImage, left: usize) -> Vec<u8> {
        let mut frame = vec![62; 1280 * 720 * 3];
        for (x, y, p) in image.enumerate_pixels() {
            let i = ((300 + y as usize) * 1280 + left + x as usize) * 3;
            if p[3] != 0 {
                frame[i..i + 3].copy_from_slice(&[p[2], p[1], p[0]]);
            }
        }
        frame
    }
    #[test]
    fn distinguishes_tool_prompts_and_rejects_unrelated_yellow() {
        let tongs = icon(include_bytes!(
            "../../../../../../../resource/image/exploration/tongs_catch_icon.png"
        ));
        let net = icon(include_bytes!(
            "../../../../../../../resource/image/exploration/bug_catch_icon.png"
        ));
        for (enabled, disabled) in [(&tongs, &net), (&net, &tongs)] {
            let detector = Prompts(Prompts::scaled(enabled).unwrap());
            assert!(detector.visible(&screen(enabled, 600)));
            assert!(!detector.visible(&screen(disabled, 600)));
            assert!(!detector.visible(&screen(enabled, 40)));
            assert!(detector.visible(&screen(
                &resize(
                    enabled,
                    enabled.width() * 9 / 10,
                    enabled.height() * 9 / 10,
                    FilterType::Triangle
                ),
                610
            )));
        }
        let yellow = RgbaImage::from_pixel(40, 40, image::Rgba([255, 208, 10, 255]));
        assert!(!Prompts(Prompts::scaled(&net).unwrap()).visible(&screen(&yellow, 600)));
    }
}
