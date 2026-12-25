//! Visual evidence for one drop. Color decisions use BGR, independent of the
//! host's stride, channel order, capture API and construction HUD layout.
use crate::grid::{Grid, Point};

pub trait Frame {
    fn size(&self) -> (usize, usize);
    fn bgr(&self, x: usize, y: usize) -> [u8; 3];
}

#[derive(Default, Copy, Clone)]
pub struct Occlusion {
    pub shaded: bool,
    pub meter: bool,
    pub name: bool,
    pub near_header: bool,
}

/// Compare exactly the central 32×32 patch. A changed pixel counts only if
/// every neighbor inside the patch also changed (3×3 erosion).
pub fn drop_visible(before: &impl Frame, after: &impl Frame, center: Point) -> bool {
    let (width, height) = before.size();
    if before.size() != after.size() || center.0 < 16 || center.1 < 16 {
        return false;
    }
    let x = center.0 as usize - 16;
    let y = center.1 as usize - 16;
    if x + 32 > width || y + 32 > height {
        return false;
    }
    let mut rows = [0u32; 32];
    for (r, row) in rows.iter_mut().enumerate() {
        for c in 0..32 {
            let a = before.bgr(x + c, y + r);
            let b = after.bgr(x + c, y + r);
            if (0..3).any(|i| a[i].abs_diff(b[i]) > 25) {
                *row |= 1 << c;
            }
        }
        // Beyond either edge the erosion kernel has no additional constraint.
        *row &= ((*row << 1) | 1) & ((*row >> 1) | (1 << 31));
    }
    let solid: u32 = (0usize..32)
        .map(|r| (rows[r.saturating_sub(1)] & rows[r] & rows[(r + 1).min(31)]).count_ones())
        .sum();
    solid * 100 >= 5 * 32 * 32
}

struct Mask {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    left: i32,
    top: i32,
    count: usize,
}

impl Mask {
    fn new(frame: &impl Frame, expected: Point, radius: i32) -> Option<Self> {
        let (width, height) = frame.size();
        let (x, y) = expected;
        if x < 0 || y < 0 || x as usize >= width || y as usize >= height {
            return None;
        }
        let left = (x - radius).max(0);
        let top = (y - radius).max(0);
        let width = width.min(x as usize + radius as usize + 1) - left as usize;
        let height = height.min(y as usize + radius as usize + 1) - top as usize;
        Some(Self {
            width,
            height,
            left,
            top,
            count: 0,
            pixels: vec![0; width * height],
        })
    }

    fn fill(&mut self, frame: &impl Frame, matches: impl Fn([i16; 3]) -> bool) {
        self.count = 0;
        for (y, row) in self.pixels.chunks_exact_mut(self.width).enumerate() {
            for (x, pixel) in row.iter_mut().enumerate() {
                let bgr = frame.bgr(self.left as usize + x, self.top as usize + y);
                *pixel = u8::from(matches(bgr.map(i16::from)));
                self.count += usize::from(*pixel);
            }
        }
    }

    fn rect(&self, x: usize, y: usize, w: usize, h: usize) -> usize {
        self.pixels
            .chunks_exact(self.width)
            .skip(y)
            .take(h)
            .map(|row| row[x..x + w].iter().map(|&v| usize::from(v)).sum::<usize>())
            .sum()
    }

    fn span(&self, width: f64, height: f64, outline: bool) -> Option<Point> {
        fn bounds(
            n: usize,
            length: f64,
            cross: f64,
            count: impl Fn(usize) -> usize,
        ) -> Option<(usize, usize)> {
            let mut edges = (0..n).filter(|&i| count(i) as f64 >= 0.42 * cross);
            let a = edges.next()?;
            let b = edges.next_back()?;
            (0.82 * length..=1.12 * length)
                .contains(&((b - a) as f64))
                .then_some((a, b))
        }
        let (x0, x1) = bounds(self.width, width, height, |x| {
            self.rect(x, 0, 1, self.height)
        })?;
        let (y0, y1) = bounds(self.height, height, width, |y| {
            self.rect(0, y, self.width, 1)
        })?;
        if outline {
            // Relaxed green thresholds can also match foliage. Require a hollow
            // center and at least one edge's worth of pixels in each corner.
            let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
            let size = (w.min(h) as f64 / 8.).round_ties_even() as usize;
            if 2 * self.rect(x0, y0, w, h) > w * h {
                return None;
            }
            for x in [x0, x1 + 1 - size] {
                for y in [y0, y1 + 1 - size] {
                    if self.rect(x, y, size, size) < size {
                        return None;
                    }
                }
            }
        }
        Some((
            self.left + (x0 + x1).div_ceil(2) as i32,
            self.top + (y0 + y1).div_ceil(2) as i32,
        ))
    }

    fn supports_edges(&self, grid: Grid, hud: Occlusion) -> bool {
        let w = (grid.right.0 / 2.).round_ties_even() as i32;
        let h = (grid.down.1 / 2.).round_ties_even() as i32;
        let x = i64::from(grid.center.0) - i64::from(self.left) - i64::from(w);
        let y = i64::from(grid.center.1) - i64::from(self.top) - i64::from(h);
        if x < 0 || y < 0 {
            return false;
        }
        let (x, y, w, h) = (
            x as usize,
            y as usize,
            (2 * w + 1) as usize,
            (2 * h + 1) as usize,
        );
        if x + w > self.width || y + h > self.height {
            return false;
        }
        let filled = self.rect(x, y, w, h);
        if (filled as f64) < 0.4 * (w * h) as f64
            || (self.count - filled) as f64 > 0.22 * (w * h) as f64
        {
            return false;
        }
        let edge = |start: usize, n: usize, span: usize, count: &dyn Fn(usize) -> usize| {
            (start..start + n.min(5)).map(count).max().unwrap_or(0) as f64 / span as f64
        };
        let col = |c| self.rect(c, y, 1, h);
        let row = |r| self.rect(x, r, w, 1);
        let west = edge(x, w, h, &col);
        let east = edge(x + w.saturating_sub(5), w, h, &col);
        let north = edge(y, h, w, &row);
        let south = edge(y + h.saturating_sub(5), h, w, &row);
        if hud.meter {
            if south >= 0.75 && west.max(east) >= 0.75 && west.min(east) >= 0.42 && north >= 0.22 {
                return true;
            }
            let mut sides = [west, east, north];
            sides.sort_unstable_by(f64::total_cmp);
            return south >= 0.60 && sides[1] >= 0.50 && sides[0] >= 0.25;
        }
        if west.min(east).min(north) >= 0.60 {
            return south >= if hud.shaded { 0.22 } else { 0.32 };
        }
        west >= if hud.name { 0.22 } else { 0.42 } && east.min(north).min(south) >= 0.42
    }
}

fn green([b, g, r]: [i16; 3]) -> bool {
    10 * b <= 3 * g && r <= g && 5 * r >= 2 * g
}

pub fn preview_radius(grid: Grid) -> Option<i32> {
    let (w, h) = (grid.right.0, grid.down.1);
    if !(1.0..=512.0).contains(&w) || !(1.0..=512.0).contains(&h) {
        return None;
    }
    Some((w.max(h) * 0.9).round_ties_even() as i32)
}

/// A clipped outline may be accepted only with a fresh grid at the target.
pub fn preview_center(
    frame: &impl Frame,
    expected: Point,
    grid: Grid,
    blocked: bool,
    hud: Occlusion,
) -> Option<Point> {
    let (w, h) = (grid.right.0, grid.down.1);
    let radius = preview_radius(grid)?;
    let mut mask = Mask::new(frame, expected, radius)?;
    let primary = |[b, g, r]: [i16; 3]| {
        if blocked {
            r >= 128 && r - g >= 52 && r - b >= 60
        } else {
            green([b, g, r]) && g >= 128
        }
    };
    mask.fill(frame, primary);
    let mut center = if blocked && (mask.count as f64) < 0.4 * w * h {
        None
    } else {
        mask.span(w, h, false)
    };
    if center.is_none() && hud.shaded && !blocked {
        mask.fill(frame, |p| green(p) && p[1] >= 104);
        center = mask.span(w, h, false);
    }
    if center.is_none() && !blocked {
        // Pale paving bleeds blue through green outlines. Try bright borders
        // first before a dimmer mask can merge the fill into the border.
        let min_b = if hud.shaded { 36 } else { 48 };
        mask.fill(frame, |[b, g, _]| b >= min_b && 5 * b >= 2 * g);
        if mask.count as f64 >= 0.35 * mask.pixels.len() as f64 {
            for (min_g, gb, gr) in [(185, 55, 35), (128, 55, 35), (104, 38, 26)] {
                if min_g == 104 && !hud.shaded {
                    break;
                }
                mask.fill(frame, |[b, g, r]| {
                    10 * b <= 7 * g && 5 * r >= 2 * g && g >= min_g && g - b >= gb && g - r >= gr
                });
                center = mask.span(w, h, true);
                if center.is_some() {
                    break;
                }
            }
        }
    }
    let near = |p: Point| {
        f64::from(p.0.abs_diff(expected.0)) <= 0.32 * w
            && f64::from(p.1.abs_diff(expected.1)) <= 0.32 * h
    };
    if let Some(p) = center
        && !(hud.near_header && f64::from(p.1.abs_diff(expected.1)) > 0.20 * h)
    {
        return near(p).then_some(p);
    }
    if !near(grid.center) {
        return None;
    }
    if hud.shaded {
        mask.fill(frame, |[b, g, r]| {
            if blocked {
                r >= 96 && r - g >= 39 && r - b >= 45
            } else {
                green([b, g, r]) && g >= 80
            }
        });
    } else if !blocked {
        mask.fill(frame, primary);
    }
    mask.supports_edges(grid, hud).then_some(grid.center)
}
