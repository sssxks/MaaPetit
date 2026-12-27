use super::super::super::template::hsv;
use super::super::{
    fishing::Rod,
    template::{Pixels, Template},
};
use super::gauge;
use image::imageops::{resize, FilterType};
use std::path::Path;

pub(super) struct Hud {
    key: Template,
    empty: Vec<Template>,
    tab: Template,
    rod: Rod,
}

fn gray([b, g, r]: [u8; 3]) -> u8 {
    ((29 * u32::from(b) + 150 * u32::from(g) + 77 * u32::from(r) + 128) >> 8) as u8
}

impl Hud {
    pub(super) fn load(root: &Path, rod: Rod) -> Option<Self> {
        let empty = image::open(root.join("exploration/food_empty.png"))
            .ok()?
            .into_luma8();
        let empty = [1., 0.90, 1.06]
            .into_iter()
            .map(|scale| {
                let template = resize(
                    &empty,
                    empty.width(),
                    (scale * f64::from(empty.height())).round() as u32,
                    FilterType::Triangle,
                );
                Template::from_image(&image::DynamicImage::ImageLuma8(template).into_rgba8())
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            key: Template::load(&root.join("exploration/food_z_key.png"))?,
            empty,
            tab: Template::load(&root.join("fishing/tool_tab.png"))?,
            rod,
        })
    }

    // The game draws the utensil placeholder on a translucent panel.
    // Exclude it by luminance regardless of the background color; a missing
    // match alone cannot authorize input without visible food artwork.
    fn equipped(&self, pixels: &Pixels, (x, y): (usize, usize)) -> bool {
        let mut gray_slot = vec![[0; 3]; 1280 * 720];
        let mut colorful = 0;
        let mut bright = 0;
        let mut dark = 255;
        for row in y - 54..y - 4 {
            for col in x - 33..x + 33 {
                let i = row * 1280 + col;
                let p = pixels[i];
                let value = gray(p);
                gray_slot[i] = [value; 3];
                if col.abs_diff(x) <= 13 && row.abs_diff(y - 30) <= 11 {
                    let [b, g, r] = p;
                    colorful += usize::from(r.max(g).max(b) - r.min(g).min(b) >= 55);
                    bright = bright.max(value);
                    dark = dark.min(value);
                }
            }
        }
        colorful >= 72
            && bright - dark >= 55
            && !self
                .empty
                .iter()
                .any(|tpl| tpl.correlates(&gray_slot, [x - 33, y - 54, 66, 50], 0.72))
    }

    pub(super) fn inspect(&self, bgr: &[u8]) -> Option<u8> {
        let pixels = bgr.as_chunks::<3>().0;
        let (x, y) = self.key.center(pixels, [1068, 583, 58, 48], 0.78, 0.80)?;
        let key = (x as usize, y as usize);
        let digit = gauge::digit(pixels, key)?;
        if self
            .tab
            .center(pixels, [1160, 535, 110, 95], 0.75, 0.75)
            .is_none()
            || self.rod.matches(bgr, 1176, 90)
            || incoming_call(pixels)
        {
            return None;
        }
        if digit == 0 && !self.equipped(pixels, key) {
            return None;
        }
        Some(digit)
    }
}

pub(in crate::actions) fn incoming_call(pixels: &Pixels) -> bool {
    let count = |x: usize, test: fn([u8; 3]) -> bool| {
        (134..186)
            .map(|row| {
                pixels[row * 1280 + x..row * 1280 + x + 52]
                    .iter()
                    .filter(|&&[b, g, r]| test(hsv(r.into(), g.into(), b.into())))
                    .count()
            })
            .sum::<usize>()
    };
    count(1120, |[h, s, v]| {
        (h <= 12 || h >= 172) && s >= 115 && v >= 175
    }) >= 400
        && count(1178, |[h, s, v]| {
            (28..=58).contains(&h) && s >= 115 && v >= 130
        }) >= 380
}
