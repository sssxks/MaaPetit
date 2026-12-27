//! Use the original game pixels when the catch is still visible.
//! An expired toast must never replace the matching OCR image with idle HUD.
use super::super::{
    cv::{Cv, AREA},
    harvest, message,
    viewport::View,
    vision::Frame,
};
use chrono::Local;
use image::{
    codecs::png::{CompressionType, FilterType, PngEncoder},
    ExtendedColorType, ImageEncoder,
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) struct Photos {
    directory: PathBuf,
    mask_uid: bool,
}

impl Photos {
    pub(super) fn new(directory: Option<&str>, mask_uid: bool) -> Self {
        let path = directory
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("screenshots/fishing");
        let path = Path::new(path);
        let directory = path
            .strip_prefix("~")
            .ok()
            .and_then(|sub| std::env::home_dir().map(|dir| dir.join(sub)))
            .unwrap_or_else(|| crate::data_dir().join(path));
        Self {
            directory,
            mask_uid,
        }
    }

    pub(super) fn save(&self, node: &str, reference: &Frame<'_>) -> super::Result {
        // Failure to restore controller scale is fatal. A failed optional
        // capture or a full disk must not invalidate the catch.
        let raw = reference.original()?;
        let fallback = Picture::of(reference);
        let image = fallback.prefer(raw.as_ref().map(Picture::of));
        match self.write(image) {
            Ok(name) => message::write(node, &format!("已保存焕彩截图：{name}")),
            Err(_) => message::write(node, "焕彩截图保存失败，继续钓鱼。"),
        }
        Ok(())
    }

    fn write(&self, image: Picture<'_>) -> Result<String, Box<dyn std::error::Error>> {
        let stamp = Local::now().format("%Y%m%d-%H%M%S-%6f").to_string();
        let id = Uuid::new_v4().simple().to_string();
        let filename = format!("{stamp}-{}.png", &id[..8]);
        fs::create_dir_all(&self.directory)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
        let Picture { bgr, width, height } = image;
        let mut rgb = bgr.to_vec();
        if self.mask_uid {
            let [l, t, r, b] =
                maapetit_diagnostic_images::uid_mask_bounds(width as u32, height as u32)?;
            for row in rgb
                .chunks_exact_mut(width * 3)
                .take(b as usize)
                .skip(t as usize)
            {
                row[l as usize * 3..r as usize * 3].fill(0);
            }
        }
        for p in rgb.as_chunks_mut::<3>().0 {
            p.swap(0, 2);
        }
        PngEncoder::new_with_quality(file.as_file_mut(), CompressionType::Fast, FilterType::Sub)
            .write_image(&rgb, width as u32, height as u32, ExtendedColorType::Rgb8)?;
        file.persist_noclobber(self.directory.join(&filename))?;
        Ok(filename)
    }
}

#[derive(Clone, Copy)]
struct Picture<'a> {
    bgr: &'a [u8],
    width: usize,
    height: usize,
}

impl<'a> Picture<'a> {
    fn of(frame: &'a Frame<'_>) -> Self {
        Self {
            bgr: frame.bgr(),
            width: frame.width(),
            height: frame.height(),
        }
    }
    fn prefer(self, raw: Option<Self>) -> Self {
        raw.and_then(Picture::content)
            .filter(|photo| !harvest::has_toast(self.bgr) || photo.has_toast())
            .unwrap_or(self)
    }

    fn content(self) -> Option<Self> {
        if self.width * 10 != self.height * 16 {
            return Some(self);
        }
        let [_, top, _, height] = View::detect(self.bgr, self.width, self.height)?
            .0
            .map(|n| n as usize);
        let stride = self.width * 3;
        Some(Self {
            bgr: &self.bgr[top * stride..(top + height) * stride],
            height,
            ..self
        })
    }
    fn has_toast(&self) -> bool {
        if self.width > 4096 || self.height > 4096 {
            return false;
        }
        if (self.width, self.height) == (1280, 720) {
            return harvest::has_toast(self.bgr);
        }
        Cv::load().is_some_and(|cv| {
            harvest::has_toast(&cv.resize(self.bgr, self.width, 3, (1280, 720), AREA))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefer_the_original_only_while_a_short_lived_toast_remains() {
        let mut pixels = vec![180; 1280 * 720 * 3];
        harvest::toast(&mut pixels, 411, 80, false);
        let ocr = Picture {
            bgr: &pixels,
            width: 1280,
            height: 720,
        };
        let mut raw = vec![0; 1280 * 800 * 3];
        fn window(bgr: &[u8]) -> Picture<'_> {
            Picture {
                bgr,
                width: 1280,
                height: 800,
            }
        }
        assert_eq!(ocr.prefer(Some(window(&raw))).bgr.as_ptr(), pixels.as_ptr());
        let start = 40 * 1280 * 3;
        raw[start..start + pixels.len()].copy_from_slice(&pixels);
        let photo = ocr.prefer(Some(window(&raw)));
        assert_eq!(photo.bgr.as_ptr(), raw[start..].as_ptr());
        assert_eq!(photo.height, 720);
    }

    #[test]
    fn only_mask_uid_in_the_final_content_and_publish_one_complete_png() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = Photos::new(directory.path().to_str(), true);
        let pixels = [77, 89, 188].repeat(1920 * 1080);
        let picture = Picture {
            bgr: &pixels,
            width: 1920,
            height: 1080,
        };
        let [l, t, r, b] = maapetit_diagnostic_images::uid_mask_bounds(1920, 1080).unwrap();
        for mask in [true, false] {
            settings.mask_uid = mask;
            let file = settings.write(picture).unwrap();
            let saved = settings.directory.join(file);
            let image = image::open(&saved).unwrap().to_rgb8();
            assert_eq!(image.dimensions(), (1920, 1080));
            assert_eq!(image.get_pixel(l - 1, t).0, [188, 89, 77]);
            for (x, y) in [(l, t), (r - 1, b - 1)] {
                assert_eq!(
                    image.get_pixel(x, y).0,
                    if mask { [0; 3] } else { [188, 89, 77] }
                );
            }
            let invalid = Photos::new(saved.to_str(), mask);
            assert!(invalid.write(picture).is_err());
        }
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    }
}
