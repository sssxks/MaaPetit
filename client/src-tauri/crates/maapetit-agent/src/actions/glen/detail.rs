use super::{
    super::{
        claim::local_ocr::{crop, Reader},
        color_template::Pixels,
        zh,
    },
    grid::{bubble, colors, Region, Slot},
    plan::Detail,
};
use image::{GrayImage, Luma};

const BADGE: Region = [545, 80, 105, 45];
const NAME: Region = [620, 185, 235, 58];
const CATEGORY: Region = [620, 240, 235, 46];
const SELL_BUTTON: Region = [620, 625, 250, 90];

pub(super) trait Screen {
    fn pixels(&self) -> &Pixels;
    fn text(&self, area: Region) -> Option<String>;
    fn counter(&self, slot: Slot) -> Option<u32>;

    fn shop(&self) -> bool {
        if !contains(self.text([20, 0, 220, 65]), &["格连商店", "glenn"]) {
            return false;
        }
        let switch = self.text([105, 648, 115, 62]);
        if contains(switch.clone(), &["卖东西", "sell"]) {
            return false;
        }
        contains(switch, &["买东西", "buy"])
            || contains(
                self.text(SELL_BUTTON),
                &["出售物品", "sellitem", "selectitem"],
            )
    }
    fn creatures(&self) -> bool {
        contains(
            self.text([880, 0, 160, 55]),
            &["生物", "creature", "critter"],
        )
    }
    fn stock(&self, slot: Slot) -> Option<u32> {
        if slot.single(self.pixels()) {
            Some(1)
        } else {
            number(&self.text(slot.stack())?).filter(|&n| n >= 2)
        }
    }

    fn detail(&self, slot: Slot) -> Option<Detail> {
        let pixels = self.pixels();
        if !slot.selected(pixels) || !bubble(pixels) {
            return None;
        }
        let name = self.text(NAME)?;
        let category = compact(&self.text(CATEGORY)?);
        let badge = self.text(BADGE)?;
        let radiant = contains(
            Some(format!("{name}{category}{badge}")),
            &["焕彩", "煥彩", "焕发了新光彩", "radiant"],
        );
        let undonated = green(pixels)
            || contains(
                Some(badge),
                &["未捐赠", "未捐贈", "undonated", "notdonated"],
            );
        Some(Detail {
            name,
            category,
            stars: stars(pixels)?,
            quantity: self.counter(slot)?,
            undonated,
            radiant,
        })
    }
}

fn compact(text: &str) -> String {
    zh::normalize(text)
        .split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase()
}
fn contains(text: Option<String>, words: &[&str]) -> bool {
    text.is_some_and(|s| {
        let norm = compact(&s);
        words.iter().any(|word| norm.contains(word))
    })
}
pub(super) fn number(text: &str) -> Option<u32> {
    let digits = text.trim().trim_start_matches(['x', '×', '*']).trim();
    digits
        .bytes()
        .all(|v| v.is_ascii_digit())
        .then(|| digits.parse().ok())
        .flatten()
        .filter(|v| (1..=9999).contains(v))
}

fn green(pixels: &Pixels) -> bool {
    colors(pixels, BADGE)
        .filter(|&[h, s, v]| (45..=85).contains(&h) && s >= 45 && v >= 80)
        .nth(179)
        .is_some()
}

fn blobs(
    pixels: &Pixels,
    region: Region,
    test: impl Fn([u8; 3]) -> bool,
) -> impl Iterator<Item = (Region, usize)> {
    let [left, top, width, _] = region;
    let mask = colors(pixels, region).map(test).collect::<Vec<_>>();
    let bounds = petit_flower::components(&mut mask.clone(), width);
    bounds.into_iter().map(move |b| {
        let area = (b.y..b.y + b.height)
            .map(|y| {
                mask[y * width + b.x..y * width + b.x + b.width]
                    .iter()
                    .filter(|&&p| p)
                    .count()
            })
            .sum();
        ([left + b.x, top + b.y, b.width, b.height], area)
    })
}
fn stars(pixels: &Pixels) -> Option<u8> {
    let count = blobs(pixels, [555, 115, 60, 75], |[_, s, v]| s <= 55 && v >= 242)
        .filter(|&([_, _, w, h], area)| {
            (8..=26).contains(&w) && (8..=26).contains(&h) && (45..=350).contains(&area)
        })
        .count();
    (1..=3).contains(&count).then_some(count as u8)
}

pub(super) fn slider(pixels: &Pixels, reader: &mut Reader) -> Option<u32> {
    let ([x, y, w, h], _) = blobs(pixels, [625, 418, 220, 54], |[h, s, v]| {
        (15..=32).contains(&h) && s > 120 && v > 150
    })
    .filter(|&([_, _, w, h], a)| {
        (18..=56).contains(&w) && (18..=50).contains(&h) && (250..=2200).contains(&a)
    })
    .max_by_key(|&(_, a)| a)?;
    let inner = [x + 3, y + 3, w - 6, h - 6];
    // A single white digit on yellow is often invisible to text detection.
    // Recognize the rendered line directly, rejecting contradictory counts.
    let mut ink = GrayImage::from_pixel((w + 14) as u32, (h + 6) as u32, Luma([255]));
    for (i, [_, s, v]) in colors(pixels, inner).enumerate() {
        if v > 210 && s < 80 {
            ink.put_pixel(
                (10 + i % (w - 6)) as u32,
                (6 + i / (w - 6)) as u32,
                Luma([0]),
            );
        }
    }
    let rendered = reader.line(&ink).and_then(|s| number(&s));
    let raw = reader
        .line(&crop(pixels.as_flattened(), inner))
        .and_then(|s| number(&s));
    match (rendered, raw) {
        (Some(a), Some(b)) if a != b => None,
        _ => rendered.or(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::glen::replay::fixture;
    #[test]
    fn read_real_badges() {
        for (i, expected) in [(1, 3), (2, 1), (3, 1)] {
            let data = fixture(i);
            let pixels = data.as_chunks::<3>().0;
            assert_eq!(stars(pixels), Some(expected));
            assert_eq!(green(pixels), i == 2);
        }
        for noise in ["0", "8.08cm", "合计831", "14/14", "1.4"] {
            assert_eq!(number(noise), None);
        }
    }
    #[test]
    #[ignore = "run test executable from package root with MAAFW_BINARY_PATH"]
    fn packaged_ocr_reads_slider() {
        let mut reader = Reader::load().unwrap();
        for (i, qty) in [(1, 1), (2, 1), (3, 14)] {
            let data = fixture(i);
            assert_eq!(
                slider(data.as_chunks::<3>().0, &mut reader),
                Some(qty),
                "fixture {i}"
            );
        }
    }
}
