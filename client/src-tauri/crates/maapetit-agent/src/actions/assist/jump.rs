use image::{GrayImage, Luma};
use imageproc::{
    contours::{find_contours, BorderType},
    distance_transform::Norm,
    geometry::{arc_length, contour_area, convex_hull},
    morphology::close_mut,
};
use std::f64::consts::PI;

use super::super::template::hsv;

pub(super) fn color(frame: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (1280 * y + x) * 3;
    hsv(frame[i + 2].into(), frame[i + 1].into(), frame[i].into())
}

pub(super) fn prompt(frame: &[u8]) -> bool {
    let pixel = |x: u32, y: u32| color(frame, 1140 + x as usize, 390 + y as usize);
    let mut warm = false;
    let mut grass = false;
    let mut mask = GrayImage::from_fn(140, 170, |x, y| {
        let [h, s, v] = pixel(x, y);
        let yellow = (18..=32).contains(&h) && s >= 130 && v >= 170;
        warm |= yellow && h <= 29;
        grass |= yellow && h > 29;
        Luma([if yellow { 255 } else { 0 }])
    });
    if !warm && !grass {
        return false;
    }
    if disc(&mut mask, &pixel, true) {
        return true;
    }
    if warm && grass {
        for (x, y, p) in mask.enumerate_pixels_mut() {
            let [h, s, v] = pixel(x, y);
            p[0] = if (18..=29).contains(&h) && s >= 130 && v >= 170 {
                255
            } else {
                0
            };
        }
        return disc(&mut mask, &pixel, false);
    }
    false
}

fn disc(mask: &mut GrayImage, pixel: &impl Fn(u32, u32) -> [u8; 3], compact: bool) -> bool {
    close_mut(mask, Norm::LInf, 2);
    for contour in find_contours::<i32>(mask) {
        if contour.border_type != BorderType::Outer || contour.parent.is_some() {
            continue;
        }
        let points = contour.points;
        let area = contour_area(&points);
        if !(900.0..=7800.0).contains(&area) {
            continue;
        }
        let (mut x, mut y, mut r, mut b) = (140, 170, 0, 0);
        for p in &points {
            x = x.min(p.x);
            y = y.min(p.y);
            r = r.max(p.x + 1);
            b = b.max(p.y + 1);
        }
        let (w, h) = ((r - x) as f64, (b - y) as f64);
        let (cx, cy) = ((r + x) as f64 / 2., (b + y) as f64 / 2.);
        if x < 6
            || y < 6
            || r > 134
            || b > 164
            || !(28.0..=112.0).contains(&cx)
            || !(51.0..=144.5).contains(&cy)
            || w.min(h) < 34.
            || w.max(h) > 104.
            || w.min(h) < 0.72 * w.max(h)
            || !(0.62..=0.86).contains(&(area / (w * h)))
        {
            continue;
        }
        let round = 4. * PI * area / arc_length(&points, true).powi(2);
        if area <= 3300. && w.max(h) <= 72. {
            // The bounding-box centre gives a conservative enclosing circle.
            let radius_sq = points
                .iter()
                .map(|p| (p.x as f64 + 0.5 - cx).powi(2) + (p.y as f64 + 0.5 - cy).powi(2))
                .fold(0., f64::max);
            if compact && round >= 0.70 && area >= 0.85 * PI * radius_sq {
                return true;
            }
            continue;
        }
        if round < 0.68
            || w.min(h) < 0.8 * w.max(h)
            || area < 0.85 * contour_area(&convex_hull(points))
        {
            continue;
        }
        let (mut core, mut white) = (0, 0);
        let (mut left, mut top, mut right, mut bottom) = (r, b, x, y);
        for py in y..b {
            for px in x..r {
                if ((px as f64 + 0.5 - cx) / w).powi(2) + ((py as f64 + 0.5 - cy) / h).powi(2)
                    > 0.31f64.powi(2)
                {
                    continue;
                }
                core += 1;
                let [_, s, v] = pixel(px as u32, py as u32);
                if s <= 70 && v >= 190 {
                    white += 1;
                    left = left.min(px);
                    top = top.min(py);
                    right = right.max(px + 1);
                    bottom = bottom.max(py + 1);
                }
            }
        }
        if (0.12..=0.50).contains(&(white as f64 / core as f64))
            && (0.18..=0.62).contains(&((right - left) as f64 / w))
            && (0.2..=0.62).contains(&((bottom - top) as f64 / h))
            && (0.35..=0.65).contains(&((left + right - 2 * x) as f64 / (2. * w)))
            && (0.35..=0.70).contains(&((top + bottom - 2 * y) as f64 / (2. * h)))
        {
            return true;
        }
    }
    false
}

#[derive(Default)]
pub(super) struct Latch {
    consumed: bool,
    misses: u8,
}

impl Latch {
    pub(super) fn observe(&mut self, visible: Option<bool>) -> bool {
        if visible == Some(false) {
            self.misses = self.misses.saturating_add(1);
            if self.misses >= 2 {
                self.consumed = false;
            }
        } else {
            self.misses = 0;
        }
        visible == Some(true) && !self.consumed
    }

    pub(super) fn pressed(&mut self) {
        self.consumed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rearm_needs_two_consecutive_clear_frames() {
        let mut latch = Latch::default();
        assert!(latch.observe(Some(true)));
        latch.pressed();
        for v in [
            Some(true),
            Some(false),
            None,
            Some(false),
            Some(true),
            Some(false),
            Some(false),
        ] {
            assert!(!latch.observe(v));
        }
        assert!(latch.observe(Some(true)));
    }
    #[test]
    fn distinguishes_hint_from_yellow_scenery() {
        let mut frame = vec![0; 1280 * 720 * 3];
        for radius in [27i32, 41] {
            frame.fill(0);
            for y in -radius..=radius {
                for x in -radius..=radius {
                    if x * x + y * y <= radius * radius {
                        let i = ((502 + y) * 1280 + 1220 + x) as usize * 3;
                        frame[i..i + 3].copy_from_slice(&[51, 191, 242]);
                    }
                }
            }
            assert_eq!(prompt(&frame), radius == 27);
        }
        for y in 490..515 {
            for x in 1209..1232 {
                let i = (y * 1280 + x) * 3;
                frame[i..i + 3].fill(240);
            }
        }
        assert!(prompt(&frame));
        for p in frame.as_chunks_mut::<3>().0 {
            p.copy_from_slice(&[51, 191, 242]);
        }
        assert!(!prompt(&frame));
    }
}
