//! Full inventory cards at the foot of a normalized construction frame.
use petit_flower::{
    mask::{Bounds, components},
    vision::Frame,
};

pub const DOCK_TOP: usize = 594;
const HEIGHT: usize = 720 - DOCK_TOP;

fn plate([b, g, r]: [u8; 3], highlighted: bool) -> bool {
    let within = if highlighted {
        (84..=105).contains(&b) && (95..=118).contains(&g) && (99..=129).contains(&r)
    } else {
        (64..=86).contains(&b) && (73..=94).contains(&g) && (80..=102).contains(&r)
    };
    within && r.saturating_sub(g) >= 3 && g.saturating_sub(b) >= 3
}

// Vertical opening followed by closing. Ignore pixels outside the image.
fn clean(mask: &mut [bool], width: usize) {
    let mut scratch = mask.to_vec();
    for expand in [false, true, true, false] {
        for (y, row) in scratch.chunks_exact_mut(width).enumerate() {
            let a = &mask[y.saturating_sub(1) * width..][..width];
            let b = &mask[y * width..][..width];
            let c = &mask[(y + 1).min(HEIGHT - 1) * width..][..width];
            for i in 0..width {
                row[i] = if expand {
                    a[i] | b[i] | c[i]
                } else {
                    a[i] & b[i] & c[i]
                };
            }
        }
        mask.copy_from_slice(&scratch);
    }
}

struct Dock {
    mask: Vec<bool>,
    width: usize,
    sx: f64,
    sy: f64,
}

impl Dock {
    fn fits(&self, w: usize, h: usize) -> bool {
        (75. * self.sx..=83. * self.sx).contains(&(w as f64))
            && (76. * self.sy..=84. * self.sy).contains(&(h as f64))
    }

    fn row(&self, x: usize, y: usize, w: usize) -> &[bool] {
        let start = y * self.width + x;
        &self.mask[start..start + w]
    }

    /// A patch of similarly colored ground can join several cards at their
    /// tops. Their bottom edges are backed by the dock and remain separate.
    fn split(&self, blob: Bounds, out: &mut Vec<Bounds>) {
        let scale = |v: f64| (v * self.sy).round_ties_even() as usize;
        let end = blob.y + blob.height;
        let lower = end - scale(28.);
        let mut strip: Vec<_> = (lower..end)
            .flat_map(|y| self.row(blob.x, y, blob.width))
            .copied()
            .collect();
        for edge in components(&mut strip, blob.width) {
            let w = edge.width;
            if !(75. * self.sx..=83. * self.sx).contains(&(w as f64)) || edge.height < scale(20.) {
                continue;
            }
            let x = blob.x + edge.x;
            let bottom = lower + edge.y + edge.height;
            let count = |y| self.row(x, y, w).iter().filter(|&&on| on).count();
            let dense = |y| count(y) * 100 >= 45 * w;
            let Some(mut top) = (blob.y..bottom).find(|&y| count(y) > 0) else {
                continue;
            };
            if (bottom - top) as f64 > 84. * self.sy {
                // Trim sparse pixels first. Only a wide merged blob at the
                // expected baseline can fall back to a nominal card height.
                if let Some(y) = (top..bottom).find(|&y| dense(y)) {
                    top = y;
                }
                let baseline = (720. - 30. * self.sy).round_ties_even() - DOCK_TOP as f64;
                if (bottom - top) as f64 > 84. * self.sy
                    && blob.width as f64 > 83. * self.sx
                    && (bottom as f64 - baseline).abs() <= 10. * self.sy
                {
                    let Some(y) = bottom.checked_sub(scale(80.)) else {
                        continue;
                    };
                    top = y;
                }
            }
            let h = bottom - top;
            if self.fits(w, h)
                && (top..top + scale(6.).max(1)).any(dense)
                && (top..bottom).map(count).sum::<usize>() * 100 >= 35 * w * h
            {
                out.push(Bounds {
                    x,
                    y: top + DOCK_TOP,
                    width: w,
                    height: h,
                });
            }
        }
    }
}

/// Accept a 1280×720 frame or just the bottom 126 rows.
pub fn boxes(frame: &impl Frame, sx: f64, sy: f64, highlighted: bool) -> Vec<Bounds> {
    let (width, height) = frame.size();
    if width == 0
        || ![720, HEIGHT].contains(&height)
        || !(0.5..=1.5).contains(&sx)
        || !(0.5..=1.5).contains(&sy)
    {
        return vec![];
    }
    let mut mask = Vec::with_capacity(width * HEIGHT);
    for y in height - HEIGHT..height {
        for x in 0..width {
            mask.push(plate(frame.bgr(x, y), highlighted));
        }
    }
    clean(&mut mask, width);
    let blobs = components(&mut mask.clone(), width);
    let dock = Dock {
        mask,
        width,
        sx,
        sy,
    };
    let mut out = vec![];
    for blob in blobs {
        if (blob.width as f64) < 75. * sx || (blob.height as f64) < 76. * sy {
            continue;
        }
        if dock.fits(blob.width, blob.height) {
            out.push(Bounds {
                y: blob.y + DOCK_TOP,
                ..blob
            });
        } else {
            dock.split(blob, &mut out);
        }
    }
    out.sort_unstable();
    out
}

pub struct Card(Vec<[u8; 3]>);

impl Frame for Card {
    fn size(&self) -> (usize, usize) {
        (80, 80)
    }
    fn bgr(&self, x: usize, y: usize) -> [u8; 3] {
        self.0[y * 80 + x]
    }
}

/// Resample a detected card at pixel centers, with edge replication.
/// Keep the 80×80 patch hot for the many candidate artwork alignments.
pub fn card(frame: &impl Frame, b: Bounds) -> Option<Card> {
    let (w, h) = frame.size();
    if b.width > w.min(1280)
        || b.height > h.min(720)
        || b.width == 0
        || b.height == 0
        || b.x.checked_add(b.width)? > w
        || b.y.checked_add(b.height)? > h
    {
        return None;
    }
    let taps = |n: usize| -> [(usize, usize, u32); 80] {
        std::array::from_fn(|i| {
            let pos = ((2 * i + 1) * n).saturating_sub(80);
            let lo = pos / 160;
            (lo, (lo + 1).min(n - 1), (pos % 160) as u32)
        })
    };
    let blend = |a: [u8; 3], b: [u8; 3], t: u32| -> [u32; 3] {
        std::array::from_fn(|i| u32::from(a[i]) * (160 - t) + u32::from(b[i]) * t)
    };
    let mut pixels = Vec::with_capacity(6400);
    let horizontal = taps(b.width);
    for (y0, y1, v) in taps(b.height) {
        for &(x0, x1, u) in &horizontal {
            let row = |y| {
                blend(
                    frame.bgr(b.x + x0, b.y + y),
                    frame.bgr(b.x + x1, b.y + y),
                    u,
                )
            };
            let (a, c) = (row(y0), row(y1));
            pixels.push(std::array::from_fn(|i| {
                ((a[i] * (160 - v) + c[i] * v + 12800) / 25600) as u8
            }));
        }
    }
    Some(Card(pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Page;
    impl Frame for Page {
        fn size(&self) -> (usize, usize) {
            (1280, 720)
        }
        fn bgr(&self, x: usize, y: usize) -> [u8; 3] {
            match (x, y) {
                (40..=99, 610..=689) => [75, 83, 90],
                (105..=164, 610..=689) => [95, 104, 112],
                (0..=1279, 600..=600) => [75, 83, 90],
                _ => [0; 3],
            }
        }
    }

    #[test]
    fn separate_hover_from_stock_on_an_ultrawide_page() {
        let first = boxes(&Page, 0.75, 1., false);
        assert_eq!(
            first,
            [Bounds {
                x: 40,
                y: 610,
                width: 60,
                height: 80
            }]
        );
        assert_eq!(
            boxes(&Page, 0.75, 1., true),
            [Bounds { x: 105, ..first[0] }]
        );
        let tile = card(&Page, first[0]).unwrap();
        for x in [0, 40, 79] {
            assert_eq!(tile.bgr(x, 79), [75, 83, 90]);
        }
    }
}
