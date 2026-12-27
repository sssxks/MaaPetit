use super::super::{color_template::Pixels, vision::Frame, zh};
use super::glyph::Glyph;
use super::Prompt;
use image::GrayImage;
use imageproc::contours::{find_contours, BorderType};
use std::path::Path;

pub(super) struct Pickup {
    key: Glyph,
    label: Glyph,
}

impl Pickup {
    pub(super) fn load(root: &Path) -> Option<Self> {
        Some(Self {
            key: Glyph::new(&image::open(root.join("interact_f.png")).ok()?.into_rgba8())?,
            label: Glyph::new(&image::open(root.join("pickup_text.png")).ok()?.into_rgba8())?,
        })
    }

    pub(super) fn locate(&self, p: &Pixels) -> Option<(i32, bool)> {
        if (340..520).any(|y| {
            p[y * 1280 + 830..y * 1280 + 880]
                .iter()
                .any(|&v| v != p[340 * 1280 + 830])
        }) {
            if let Some((_, cy)) = self.key.center(p, [830, 340, 50, 180], 0.86, 0.84) {
                let bare = self
                    .label
                    .center(p, [865, cy as usize - 26, 220, 52], 0.88, 0.86)
                    .is_some_and(|(x, y)| !trailing(p, x as usize - 40, y as usize - 17));
                return Some((cy, bare));
            }
        }
        selected(p).map(|y| (y, false))
    }

    pub(super) fn probe(&self, f: &Frame<'_>) -> Prompt {
        let Some((cy, bare)) = self.locate(f.bgr().as_chunks::<3>().0) else {
            return Prompt::Pending;
        };
        if bare {
            return Prompt::Pick;
        }
        let Some(mut hits) = f.ocr([875, cy - 24, 195, 48]) else {
            return Prompt::Pending;
        };
        hits.retain(|h| {
            !h.text.trim().is_empty() && (2 * h.rect.y + h.rect.height - 2 * cy).abs() <= 36
        });
        hits.sort_by_key(|h| h.rect.x);
        let mut label = String::new();
        let mut end = None;
        for h in hits {
            if end.is_some_and(|e| h.rect.x > e + 24) {
                break;
            }
            end = Some(h.rect.x + h.rect.width);
            label.push_str(&h.text);
        }
        let mut label = zh::normalize(&label);
        label.retain(|c| !c.is_whitespace() && !"·•:：".contains(c));
        match label.as_str() {
            "拾取" => Prompt::Pick,
            "" => Prompt::Pending,
            _ => Prompt::Other,
        }
    }
}

// Text following 拾取 inside the same dark pill (e.g. 拾取雪球) invalidates the fast path.
fn trailing(p: &Pixels, x: usize, y: usize) -> bool {
    let mut ink = 0;
    let end = (x + 124).min(1085);
    if end < x + 66 {
        return false;
    }
    for col in x + 58..end {
        let charcoal = |row: usize| {
            (row..row + 4)
                .filter(|r| {
                    let [b, g, r] = p[r * 1280 + col];
                    b.abs_diff(43) <= 22 && g.abs_diff(46) <= 22 && r.abs_diff(54) <= 22
                })
                .count()
                >= 2
        };
        if charcoal(y + 1) && charcoal(y + 29) {
            ink += (y + 5..y + 29)
                .filter(|r| {
                    let [b, g, r] = p[r * 1280 + col];
                    b >= 160 && g >= 180 && r >= 185
                })
                .count();
            if ink >= 12 {
                return true;
            }
        }
    }
    false
}

fn selected(p: &Pixels) -> Option<i32> {
    let mut bytes = Vec::with_capacity(240 * 260);
    for y in 300..560 {
        bytes.extend(p[y * 1280 + 860..y * 1280 + 1100].iter().map(|&[b, g, r]| {
            u8::from((37..=48).contains(&b) && (41..=51).contains(&g) && (48..=59).contains(&r))
        }));
    }
    if bytes.iter().map(|&v| u32::from(v)).sum::<u32>() < 100 {
        return None;
    }
    let mask = GrayImage::from_raw(240, 260, bytes)?;
    let mut selected = None;
    for contour in find_contours::<i32>(&mask) {
        if contour.border_type != BorderType::Outer {
            continue;
        }
        let mut bounds = [240, 260, 0, 0];
        let mut area = 0;
        let mut prev = *contour.points.last()?;
        for &pt in &contour.points {
            bounds[0] = bounds[0].min(pt.x);
            bounds[1] = bounds[1].min(pt.y);
            bounds[2] = bounds[2].max(pt.x);
            bounds[3] = bounds[3].max(pt.y);
            area += prev.x * pt.y - prev.y * pt.x;
            prev = pt;
        }
        let [x, y, right, bottom] = bounds;
        let (w, h) = (right - x + 1, bottom - y + 1);
        let cy = 300 + y + h / 2;
        if x > 30
            || w < 100
            || !(32..=64).contains(&h)
            || !(340..=520).contains(&cy)
            || area.abs() * 2 < 3 * w * h
        {
            continue;
        }
        let (mut glyph, mut backing) = (0, 0);
        for row in cy - 10..cy + 10 {
            for col in 830..860 + x {
                let [b, g, r] = p[(row * 1280 + col) as usize];
                glyph += i32::from(b >= 155 && g >= 170 && r >= 180);
                backing += i32::from(
                    (36..=80).contains(&b) && (50..=95).contains(&g) && (60..=105).contains(&r),
                );
            }
        }
        if glyph >= 5 && backing >= 60 && selected.replace(cy).is_some() {
            return None;
        }
    }
    selected
}
