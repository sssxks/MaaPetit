//! A player standing on the bank is not competition. Require a coral float
//! or a narrow white fishing line over water twice on the same side of the deck.
use super::vision::canal;
use crate::actions::{input::Session, template::hsv, vision::Frame};
use image::{GrayImage, Luma};
use imageproc::distance_transform::euclidean_squared_distance_transform as distances;
use std::time::Duration;

const WIDTH: usize = 1280;
type Point = [usize; 2];
type Pixels = [[u8; 3]];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Float,
    Line,
}
struct Hit {
    kind: Kind,
    x: f32,
    y: f32,
    strength: f32,
}
impl Hit {
    fn agrees(&self, next: &Self) -> bool {
        self.kind == next.kind && (self.x - next.x).hypot(self.y - next.y) <= 120.
    }
}

pub(super) fn occupied(
    session: &Session<'_>,
    frame: &Frame<'_>,
    aiming: bool,
    reticle: Option<[i32; 2]>,
) -> Result<bool, &'static str> {
    const INTERRUPTED: &str = "街市抢鱼回避检查中断。";
    if (frame.width(), frame.height()) != (WIDTH, 720) {
        return Err(INTERRUPTED);
    }
    let Some(area) = Area::new(frame.bgr()) else {
        return Ok(false);
    };
    let Some(first) = area.detect(frame.bgr(), aiming, reticle) else {
        return Ok(false);
    };
    if !session.wait(Duration::from_millis(if aiming { 90 } else { 110 }))
        || session.foreground().is_none()
    {
        return Err(INTERRUPTED);
    }
    let fresh = session.capture().ok_or(INTERRUPTED)?;
    if (fresh.width(), fresh.height()) != (WIDTH, 720) {
        return Err(INTERRUPTED);
    }
    Ok(area
        .detect(fresh.bgr(), aiming, reticle)
        .is_some_and(|hit| first.agrees(&hit)))
}

struct Area {
    mask: Vec<u8>,
    left: usize,
    right: usize,
    wall: usize,
}

impl Area {
    fn new(bgr: &[u8]) -> Option<Self> {
        let mask = canal(bgr);
        if mask.iter().filter(|&&v| v == 1).count() < 800 {
            return None;
        }
        // A stationary angler faces the canal. The first substantial deck
        // on either side separates this basin from the opposite one.
        let deck = |x: &usize| {
            mask.as_chunks::<320>()
                .0
                .iter()
                .filter(|row| row[*x] == 2)
                .count()
                >= 24
        };
        let left = (0..160).rev().find(deck).map_or(0, |x| x * 4 + 20);
        let right = (160..320).find(deck).map_or(WIDTH, |x| x * 4 - 16);
        let mut area = Self {
            mask,
            left,
            right,
            wall: 140,
        };
        let mut heights = vec![];
        let pixels = bgr.as_chunks::<3>().0;
        for x in (180..1100).step_by(30) {
            let mut count = 0;
            let mut bottom = 0;
            for y in 65..225 {
                let [b, g, r] = pixels[y * WIDTH + x].map(i32::from);
                if b.max(g).max(r) >= 162 && area.wet(x, y) && hsv(r, g, b)[0] >= 104 {
                    count += 1;
                    bottom = y;
                }
            }
            if count >= 10 {
                heights.push(bottom);
            }
        }
        if heights.len() >= 4 {
            heights.sort_unstable();
            area.wall = (heights[heights.len() / 2] + 8).max(135);
        }
        Some(area)
    }
    fn wet(&self, x: usize, y: usize) -> bool {
        self.mask[y * 192 / 720 * 320 + x / 4] == 1
    }
    fn detect(&self, bgr: &[u8], aiming: bool, reticle: Option<[i32; 2]>) -> Option<Hit> {
        let pixels = bgr.as_chunks::<3>().0;
        let mut floats = vec![];
        let mut lines = vec![];
        for y in 92..520 {
            for x in self.left..self.right {
                let [b, g, r] = pixels[y * WIDTH + x].map(i32::from);
                let red = (95..490).contains(&y) && r >= 150 && r - b >= 45 && r - g >= 15;
                let white = (!aiming || reticle.is_some())
                    && r >= 165
                    && g >= 175
                    && b >= 175
                    && r.max(g).max(b) >= 200
                    && hsv(r, g, b)[1] <= 85;
                if !(red || white) || (y < 270 && x < 384) || !self.wet(x, y) {
                    continue;
                }
                let dx = x as f32 - 640.;
                let dy = y as f32 - 420.;
                if ((285..340).contains(&y) && (558..722).contains(&x))
                    || if aiming {
                        (dx / 82.).powi(2) + ((dy - 8.) / 108.).powi(2) <= 1.
                    } else {
                        dx * dx + dy * dy <= 62. * 62.
                    }
                {
                    continue;
                }
                let radius = if red { 8 } else { 6 };
                if x < radius
                    || x + radius >= WIDTH
                    || !self.wet(x - radius, y)
                    || !self.wet(x + radius, y)
                    || !self.wet(x, y - radius)
                    || !self.wet(x, y + radius)
                {
                    continue;
                }
                if red {
                    floats.push([x, y]);
                } else if !reticle.is_some_and(|target| own_line(x as f32, y as f32, target)) {
                    lines.push([x, y]);
                }
            }
        }
        self.best(pixels, floats, Kind::Float)
            .or_else(|| self.best(pixels, lines, Kind::Line))
    }

    fn best(&self, pixels: &Pixels, points: Vec<Point>, kind: Kind) -> Option<Hit> {
        let (min, max, radius) = match kind {
            Kind::Float => (12, 500, 9),
            Kind::Line => (36, 2600, 3),
        };
        if points.len() < min {
            return None;
        }
        // Group only candidate pixels. The 9/3 px gaps correspond to the
        // original 9×9/3×3 dilation followed by eight-way connectivity.
        let mut pending = vec![false; WIDTH * 520];
        for &[x, y] in &points {
            pending[y * WIDTH + x] = true;
        }
        let mut result: Option<Hit> = None;
        let mut cluster = vec![];
        for [x, y] in points {
            if !std::mem::take(&mut pending[y * WIDTH + x]) {
                continue;
            }
            cluster.clear();
            cluster.push([x, y]);
            let mut i = 0;
            let (mut left, mut right, mut top, mut bottom) = (x, x, y, y);
            let (mut sx, mut sy) = (0, 0);
            while i < cluster.len() {
                let [x, y] = cluster[i];
                i += 1;
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
                sx += x;
                sy += y;
                for row in y - radius..=(y + radius).min(519) {
                    for col in x.saturating_sub(radius)..=(x + radius).min(WIDTH - 1) {
                        if row.abs_diff(y).pow(2) + col.abs_diff(x).pow(2) <= radius * radius + 1
                            && std::mem::take(&mut pending[row * WIDTH + col])
                        {
                            cluster.push([col, row]);
                        }
                    }
                }
            }
            if !(min..=max).contains(&i) {
                continue;
            }
            let (x, y) = (sx as f32 / i as f32, sy as f32 / i as f32);
            let (w, h) = (right - left + radius, bottom - top + radius);
            let strength = match kind {
                Kind::Float => {
                    if w.max(h) > 48 || y < self.wall as f32 {
                        continue;
                    }
                    let wet = (0..16)
                        .filter(|&j| {
                            let (sin, cos) = (std::f32::consts::TAU * j as f32 / 16.).sin_cos();
                            self.wet(
                                ((x + 28. * cos).round() as usize).min(WIDTH - 1),
                                (y + 28. * sin).round() as usize,
                            )
                        })
                        .count();
                    if wet < 12 {
                        continue;
                    }
                    i as f32
                }
                Kind::Line => {
                    let diagonal = (w as f32).hypot(h as f32);
                    if h < 28
                        || diagonal < 48.
                        || bottom + 2 < self.wall
                        || i as f32 > 6.5 * diagonal
                    {
                        continue;
                    }
                    if !self.flanked(pixels, &cluster, [left, top, right, bottom]) {
                        continue;
                    }
                    diagonal
                }
            };
            if result.as_ref().is_none_or(|old| strength > old.strength) {
                result = Some(Hit {
                    kind,
                    x,
                    y,
                    strength,
                });
            }
        }
        result
    }

    fn flanked(&self, pixels: &Pixels, points: &[Point], [x0, y0, x1, y1]: [usize; 4]) -> bool {
        let (x0, y0) = (x0.saturating_sub(12), y0 - 12);
        let mut patch = GrayImage::new(((x1 + 13).min(WIDTH) - x0) as u32, (y1 + 13 - y0) as u32);
        for &[x, y] in points {
            patch.put_pixel((x - x0) as u32, (y - y0) as u32, Luma([255]));
        }
        let mut total = 0;
        let mut blue = 0;
        for (x, y, d) in distances(&patch).enumerate_pixels() {
            if d[0] <= 4. || d[0] > 64. {
                continue;
            }
            total += 1;
            let (x, y) = (x0 + x as usize, y0 + y as usize);
            let [b, g, r] = pixels[y * WIDTH + x].map(i32::from);
            if r <= 32 && b - r >= 70 && hsv(r, g, b)[1] >= 170 && self.wet(x, y) {
                blue += 1;
            }
        }
        if total < 70 || blue * 100 < total * 58 {
            return false;
        }
        for p in patch.as_mut() {
            *p = 255 - *p;
        }
        distances(&patch).iter().filter(|&&d| d > 2.6 * 2.6).count() * 10 <= points.len()
    }
}

fn own_line(x: f32, y: f32, [rx, ry]: [i32; 2]) -> bool {
    let (rx, ry) = (rx as f32, ry as f32);
    if ((x - rx) / 112.).powi(2) + ((y - ry) / 88.).powi(2) <= 1. {
        return true;
    }
    let (dx, dy) = (rx - 640., ry - 385.);
    let (x, y) = (x - 640., y - 385.);
    let t = ((x * dx + y * dy) / (dx * dx + dy * dy).max(1.)).clamp(0., 1.);
    (x - t * dx).hypot(y - t * dy) <= 38.
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use imageproc::{
        drawing::{
            draw_filled_circle_mut, draw_filled_rect_mut, draw_hollow_ellipse_mut,
            draw_line_segment_mut,
        },
        rect::Rect,
    };

    const WHITE: Rgb<u8> = Rgb([248; 3]);
    const RED: Rgb<u8> = Rgb([70, 90, 235]);
    fn scene() -> RgbImage {
        let mut image = RgbImage::new(1280, 720);
        draw_filled_rect_mut(
            &mut image,
            Rect::at(0, 75).of_size(1280, 335),
            Rgb([145, 95, 4]),
        );
        draw_filled_rect_mut(
            &mut image,
            Rect::at(740, 90).of_size(240, 430),
            Rgb([205, 110, 80]),
        );
        image
    }

    #[test]
    fn rejects_overlay_nameplates_and_cast_beyond_bridge() {
        let mut img = scene();
        draw_filled_circle_mut(&mut img, (314, 231), 7, RED);
        for x in [400, 420, 440] {
            draw_filled_rect_mut(&mut img, Rect::at(x, 210).of_size(14, 16), WHITE);
        }
        draw_filled_rect_mut(&mut img, Rect::at(510, 165).of_size(220, 40), Rgb([42; 3]));
        draw_line_segment_mut(&mut img, (535., 185.), (720., 185.), WHITE);
        draw_line_segment_mut(&mut img, (1040., 170.), (1180., 270.), WHITE);
        draw_filled_circle_mut(&mut img, (1150, 323), 7, RED);
        let area = Area::new(&img).unwrap();
        assert!(area.detect(&img, false, None).is_none());
        let mut img = scene();
        draw_line_segment_mut(&mut img, (360., 175.), (415., 225.), WHITE);
        draw_line_segment_mut(&mut img, (415., 225.), (480., 255.), WHITE);
        draw_line_segment_mut(&mut img, (480., 255.), (525., 248.), WHITE);
        let line = Area::new(&img).unwrap().detect(&img, false, None).unwrap();
        assert_eq!(line.kind, Kind::Line);
    }

    #[test]
    fn aim_masks_own_line_and_reticle_but_sees_another_players_rod() {
        let mut img = scene();
        draw_hollow_ellipse_mut(&mut img, (520, 245), 64, 42, WHITE);
        draw_line_segment_mut(&mut img, (640., 385.), (520., 245.), WHITE);
        let area = Area::new(&img).unwrap();
        let ring = Some([520, 245]);
        assert!(area.detect(&img, true, ring).is_none());
        assert!(area.detect(&img, true, None).is_none());
        draw_line_segment_mut(&mut img, (395., 160.), (505., 260.), WHITE);
        assert_eq!(area.detect(&img, true, ring).unwrap().kind, Kind::Line);
        assert!(area.detect(&img, true, None).is_none());
        draw_filled_circle_mut(&mut img, (470, 235), 7, RED);
        assert_eq!(area.detect(&img, true, None).unwrap().kind, Kind::Float);
    }

    #[test]
    fn confirmation_requires_same_kind_and_nearby_second_hit() {
        let area = Area::new(&scene()).unwrap();
        let hit = |x| {
            let mut img = scene();
            draw_filled_circle_mut(&mut img, (x, 235), 7, RED);
            area.detect(&img, false, None).unwrap()
        };
        let first = hit(470);
        assert!(first.agrees(&hit(585)));
        assert!(!first.agrees(&hit(600)));
        assert!(!first.agrees(&Hit {
            kind: Kind::Line,
            ..hit(480)
        }));
    }
}
