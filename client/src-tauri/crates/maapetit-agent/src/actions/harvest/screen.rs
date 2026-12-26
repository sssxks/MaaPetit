use super::super::vision::TextHit;
use super::{catalog, Event, Rarity};
use image::{GrayImage, Luma};

pub(super) const STACK: [i32; 4] = [64, 326, 450, 128];
pub(super) const DIALOGUE: [i32; 4] = [370, 536, 530, 136];
const WIDTH: usize = 1280;
type Pixels = [[u8; 3]];

fn neutral([b, g, r]: [u8; 3], sat: u8) -> bool {
    let v = r.max(g).max(b);
    255 * u16::from(v - r.min(g).min(b)) < u16::from(sat) * u16::from(v)
}
fn value([b, g, r]: [u8; 3]) -> u8 {
    r.max(g).max(b)
}
fn white(p: [u8; 3]) -> bool {
    value(p) > 205 && neutral(p, 55)
}

#[derive(Default)]
pub(super) struct Signature(Vec<u64>);
impl Signature {
    pub(super) fn same(&self, previous: &Self) -> bool {
        if self.0.len() != previous.0.len() {
            return false;
        }
        let mut union = 0;
        let mut difference = 0;
        for (a, b) in self.0.iter().zip(&previous.0) {
            union += (a | b).count_ones();
            difference += (a ^ b).count_ones();
        }
        union >= 12 && difference <= 8.max(union / 10)
    }
    fn read(pixels: &Pixels, [x, y, w, h]: [i32; 4], stroke: fn([u8; 3]) -> bool) -> Self {
        let mut words = vec![0; ((w * h) as usize).div_ceil(256)];
        let points = (y..y + h).step_by(2).flat_map(|row| {
            (x..x + w)
                .step_by(2)
                .map(move |col| (row * 1280 + col) as usize)
        });
        for (i, p) in points.enumerate() {
            words[i / 64] |= u64::from(stroke(pixels[p])) << (i % 64);
        }
        Self(words)
    }
}

pub(super) fn bubble(pixels: &Pixels) -> Option<Signature> {
    let cream = (540..668)
        .step_by(4)
        .flat_map(|y| (370..898).step_by(4).map(move |x| pixels[y * WIDTH + x]))
        .filter(|&[b, g, r]| {
            (190..=238).contains(&b)
                && (215..=252).contains(&g)
                && (220..=254).contains(&r)
                && r >= b + 10
        })
        .count();
    if cream * 100 < 62 * 132 * 32 {
        return None;
    }
    let signature = Signature::read(pixels, DIALOGUE, |p| value(p) < 175);
    let ink = signature.0.iter().map(|w| w.count_ones()).sum::<u32>();
    (ink >= 50).then_some(signature)
}

fn strip(pixels: &Pixels, y: usize) -> &Pixels {
    &pixels[y * WIDTH + 66..y * WIDTH + 220]
}
fn visible(pixels: &Pixels) -> bool {
    let mut count = 0;
    let mut left = 0;
    for y in 396..426 {
        for (i, &p) in strip(pixels, y)[2..].iter().enumerate() {
            if white(p) {
                count += 1;
                left += usize::from(i < 60);
            }
        }
    }
    if !(55..=2600).contains(&count) || left < 45 {
        return false;
    }
    let mut pill: Vec<_> = (388..434)
        .flat_map(|y| strip(pixels, y).iter().copied().map(value))
        .collect();
    let index = pill.len() * 45 / 100;
    let background = *pill.select_nth_unstable(index).1;
    if background > 75 {
        let outside = (364..384)
            .chain(438..458)
            .flat_map(|y| strip(pixels, y))
            .map(|&p| u32::from(value(p)))
            .sum::<u32>();
        if outside < (u32::from(background) + 10) * 40 * 154 {
            return false;
        }
    }
    let badge = GrayImage::from_fn(42, 42, |x, y| {
        let [b, g, r] = pixels[(390 + y as usize) * WIDTH + 22 + x as usize].map(u32::from);
        Luma([((29 * b + 150 * g + 77 * r + 128) >> 8) as u8])
    });
    imageproc::edges::canny(&badge, 50., 140.)
        .as_raw()
        .iter()
        .filter(|&&p| p != 0)
        .take(60)
        .count()
        == 60
}

// In co-op the item name is shifted up and the friend's name is dimmer.
fn friend(pixels: &Pixels, cy: usize) -> bool {
    let mut upper = 0;
    let mut lower = 0;
    let mut sub = 0;
    for y in cy - 20..=cy + 20 {
        for &p in &strip(pixels, y)[2..72] {
            if white(p) {
                upper += usize::from(y + 6 <= cy);
                lower += usize::from(y >= cy + 5);
            }
            if (cy + 6..=cy + 18).contains(&y) && neutral(p, 65) && (125..=215).contains(&value(p))
            {
                sub += 1
            }
        }
    }
    upper >= 25 && lower <= 8.max(upper / 6) && sub >= 18
}

fn rarity(pixels: &Pixels, cy: usize) -> Option<Rarity> {
    let (mut n, mut gold, mut purple) = (0, 0, 0);
    for y in cy - 19..=cy + 19 {
        for x in 24usize..=62 {
            if !(196..=361).contains(&(x.abs_diff(43).pow(2) + y.abs_diff(cy).pow(2))) {
                continue;
            }
            n += 1;
            let [b, g, r] = pixels[y * WIDTH + x].map(i32::from);
            if r - b >= 70 && g - b >= 45 && r >= 150 && g >= 115 && b <= 125 {
                gold += 1;
            }
            if b - g >= 16 && r - g >= 14 && (95..=235).contains(&r.max(b)) {
                purple += 1;
            }
        }
    }
    if gold * 4 >= n && gold > purple {
        Some(Rarity::Gold)
    } else if purple * 4 >= n && purple > gold {
        Some(Rarity::Purple)
    } else {
        None
    }
}

pub(super) struct Toast {
    pub(super) signature: Signature,
    flags: [(bool, Option<Rarity>); 2],
}

impl Toast {
    pub(super) fn detect(pixels: &Pixels) -> Option<Self> {
        if !visible(pixels) {
            return None;
        }
        let flags = [355, 411].map(|y| (friend(pixels, y), rarity(pixels, y)));
        let signature = Signature::read(pixels, [64, 326, 320, 128], white);
        Some(Self { signature, flags })
    }
    pub(super) fn same(&self, other: &Self) -> bool {
        self.flags == other.flags && self.signature.same(&other.signature)
    }
    pub(super) fn rows(&self, hits: &[TextHit]) -> [Option<Row>; 2] {
        std::array::from_fn(|slot| {
            let (friend, badge) = self.flags[slot];
            let mut parts: Vec<_> = hits
                .iter()
                .filter(|h| {
                    let (x, y) = center(h);
                    (64..514).contains(&x)
                        && (326..454).contains(&y)
                        && usize::from(y >= 382) == slot
                        && h.rect.height < 44
                        && h.score >= 0.35
                        && !h.text.trim().is_empty()
                })
                .collect();
            parts.sort_by_key(|h| h.rect.x);
            let main = parts.iter().find(|h| h.score >= 0.72)?;
            let y = center(main).1;
            let line = parts
                .iter()
                .filter(|h| h.score >= 0.72 && center(h).1.abs_diff(y) <= 10)
                .map(|h| h.text.trim())
                .collect::<Vec<_>>()
                .join(" ");
            let other = parts
                .iter()
                .any(|h| center(h).1.abs_diff(y) > 10 && h.rect.x < 130);
            if friend || other {
                return Some(Row {
                    key: format!("friend:{line}"),
                    event: None,
                });
            }
            let event = catalog::toast(&line, badge);
            let key = event
                .as_ref()
                .and_then(|e| e.catch.name.clone())
                .unwrap_or(line);
            Some(Row { key, event })
        })
    }
}

fn center(h: &TextHit) -> (i32, i32) {
    (h.rect.x + h.rect.width / 2, h.rect.y + h.rect.height / 2)
}
pub(super) struct Row {
    pub(super) key: String,
    pub(super) event: Option<Event>,
}

pub(super) fn dialogue(mut hits: Vec<TextHit>) -> Option<Event> {
    hits.retain(|h| {
        let (x, y) = center(h);
        h.score >= 0.65 && (370..900).contains(&x) && (536..672).contains(&y) && h.rect.height < 90
    });
    hits.sort_by_key(|h| (center(h).1 / 12, h.rect.x));
    catalog::dialogue(
        &hits
            .iter()
            .map(|h| h.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    )
}
