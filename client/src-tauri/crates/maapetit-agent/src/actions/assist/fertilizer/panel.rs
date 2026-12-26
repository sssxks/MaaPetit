use super::{Rect, CLOSE};
use crate::actions::zh;
type Pixel = [u8; 3];

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) struct Batch {
    pub(super) bags: u16,
    pub(super) minutes: u16,
}

fn before<'a>(text: &'a str, unit: &str) -> Option<&'a str> {
    let (prefix, _) = text.split_once(unit)?;
    let digits = prefix.rsplit(|c: char| !c.is_ascii_digit()).next()?;
    (!digits.is_empty()).then_some(digits)
}

impl Batch {
    pub(super) fn parse(materials: &str, summary: &str) -> Option<Self> {
        let compact = materials.replace(' ', "");
        let count = compact.strip_suffix("/50")?;
        if count.len() > 2
            || !count.bytes().all(|c| c.is_ascii_digit())
            || !(1..=50).contains(&count.parse::<u16>().ok()?)
        {
            return None;
        }
        let text = zh::normalize(&summary.split_whitespace().collect::<String>());
        let digits = before(&text, "份")?;
        let bags = digits.parse::<u16>().ok()?;
        if digits.len() > 2
            || !text.contains("开始配肥")
            || !(bags == 2 || ((10..=75).contains(&bags) && bags.is_multiple_of(5)))
        {
            return None;
        }
        let minutes = bags.max(10) * 16;
        // A missing unit can be inferred from the tier. Conflicting digits
        // indicate that the two OCR fields came from different recipes.
        for (unit, expected) in [("小时", minutes / 60), ("分钟", minutes % 60)] {
            if let Some(value) = before(&text, unit) {
                if value.parse::<u16>().ok()? != expected {
                    return None;
                }
            }
        }
        Some(Self { bags, minutes })
    }
}

pub(super) struct Panel<'a> {
    pixels: &'a [Pixel],
    pub(super) inventory: bool,
    pub(super) cross: bool,
}

fn crop(pixels: &[Pixel], [x, y, w, h]: Rect) -> impl Iterator<Item = Pixel> + '_ {
    pixels.as_chunks::<1280>().0[y as usize..(y + h) as usize]
        .iter()
        .flat_map(move |row| row[x as usize..(x + w) as usize].iter().copied())
}

fn contrast(pixels: &[Pixel], rect: Rect) -> (usize, usize) {
    let (mut light, mut dark) = (0, 0);
    for rgb in crop(pixels, rect) {
        light += usize::from(rgb.iter().all(|&c| c > 190));
        dark += usize::from(rgb.iter().all(|&c| c < 100));
    }
    (light * 100, dark * 100)
}

impl<'a> Panel<'a> {
    pub(super) fn new(pixels: &'a [Pixel]) -> Self {
        let cream = crop(pixels, [68, 140, 26, 430])
            .filter(|&[b, g, r]| (185..=232).contains(&b) && g >= 208 && r >= 210)
            .count();
        let (light, dark) = contrast(pixels, CLOSE);
        Self {
            pixels,
            inventory: cream * 100 > 26 * 430 * 55,
            cross: light > 56 * 47 * 8 && dark > 56 * 47 * 25,
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.inventory && self.cross
    }

    pub(super) fn signature(&self) -> Option<Vec<bool>> {
        let (light, dark) = contrast(self.pixels, [1042, 652, 87, 28]);
        if light < 87 * 28 * 8 || dark < 87 * 28 * 20 {
            return None;
        }
        Some(
            crop(self.pixels, [1016, 581, 112, 45])
                .map(|[b, g, r]| b >= 65 && g >= 187 && r >= 210)
                .collect(),
        )
    }

    pub(super) fn close_icon(&self) -> Vec<i64> {
        crop(self.pixels, CLOSE)
            .map(|[b, g, r]| {
                (29 * i64::from(b) + 150 * i64::from(g) + 77 * i64::from(r) + 128) / 256
            })
            .collect()
    }

    pub(super) fn gone(&self, original: &[i64]) -> bool {
        if self.inventory || self.cross {
            return false;
        }
        // Reject loading screens and black fades with a channel stddev <= 10.
        let (mut n, mut sum, mut power) = (0i64, 0i64, 0i64);
        for row in self.pixels.as_chunks::<1280>().0.iter().step_by(12) {
            for &v in row.iter().step_by(12).flatten() {
                n += 1;
                sum += i64::from(v);
                power += i64::from(v) * i64::from(v);
            }
        }
        if power * n - sum * sum <= 100 * n * n {
            return false;
        }
        // Under a modal overlay the close icon dims but keeps the same shape.
        let mut x = 0;
        let mut y = 0;
        let mut xy = 0;
        let mut xx = 0;
        let mut yy = 0;
        for (a, &b) in self.close_icon().into_iter().zip(original) {
            x += a;
            y += b;
            xy += a * b;
            xx += a * a;
            yy += b * b;
        }
        let n = original.len() as i64;
        let cov = n * xy - x * y;
        cov <= 0
            || (cov as f64).powi(2)
                <= 0.85 * 0.85 * (n * xx - x * x) as f64 * (n * yy - y * y) as f64
    }
}

#[test]
fn ingredient_count_output_and_elapsed_units_must_agree() {
    for (ingredients, summary, expected) in [
        ("0/50", "50份 开始配肥", None),
        ("51/50", "50份 开始配肥", None),
        ("17/50", "13小时20分钟 50份 MAX 开始配肥", Some((50, 800))),
        ("17/50", "13小時20分鐘 50份 MAX 開始配肥", Some((50, 800))),
        ("17/50", "13小时20分钟 17份 开始配肥", None),
        ("17/50", "13小时20分钟 55份 开始配肥", None),
        ("17/50", "8小时 50份 开始配肥", None),
        ("17/50", "13小时 50份 开始配肥", Some((50, 800))),
        ("17/50", "13小时20分钟 50份", None),
        ("1/50", "2份 开始配肥", Some((2, 160))),
        ("5/50", "10份 开始配肥", Some((10, 160))),
        ("50/50", "20小时 75份 开始配肥", Some((75, 1200))),
    ] {
        assert_eq!(
            Batch::parse(ingredients, summary).map(|b| (b.bags, b.minutes)),
            expected,
            "{summary}"
        );
    }
}
