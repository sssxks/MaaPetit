//! Independent evidence for a passable eye-level bearing, checked twice
//! before moving. Fixed ROIs refer to the centred 1280 x 720 viewport.
use super::{
    super::cv::Cv,
    associate::crop,
    lane::part,
    shore::{count, ratio},
    terrain::snow,
    tongs::hsv,
};

type Area = [usize; 4];
fn share([l, t, r, b]: Area, yes: impl Fn(usize, usize) -> bool) -> f64 {
    let mut n = 0;
    for y in t..b {
        for x in l..r {
            n += usize::from(yes(x, y))
        }
    }
    n as f64 / ((r - l) * (b - t)) as f64
}
fn thirds([l, t, r, b]: Area) -> [Area; 3] {
    let a = l + (r - l).div_ceil(3);
    let c = r - (r - l) / 3;
    [[l, t, a, b], [a, t, c, b], [c, t, r, b]]
}
pub(super) fn sand(m: &[u8]) -> bool {
    part(m, [106, 69, 202, 98], |v| v == 3) >= 0.45
}
pub(super) fn safe(m: &[u8], dry: bool) -> bool {
    if part(m, [135, 54, 185, 102], |v| v == 1) >= 0.05 {
        return false;
    }
    if dry {
        part(m, [113, 54, 207, 106], |v| v == 1) < 0.02
            && thirds([113, 54, 207, 88])
                .into_iter()
                .all(|r| part(m, r, |v| v >= 2) >= 0.55)
    } else {
        [113, 183]
            .into_iter()
            .all(|x| part(m, [x, 58, x + 24, 106], |v| v == 2) >= 0.50)
    }
}
pub(super) struct View<'a> {
    pub cv: &'a Cv,
    pub frame: &'a [u8],
    pub ocean: &'a [u8],
    pub pier: &'a [u8],
    pub ground: &'a [u8],
}
impl View<'_> {
    fn g(&self, x: usize, y: usize) -> u8 {
        self.ground[(y * 192 / 720) * 320 + x / 4]
    }
    fn sea(&self, x: usize, y: usize) -> bool {
        self.ocean[y * 1280 + x] != 0
            && matches!(hsv(self.frame, x, y), [90..=119, 75..=255, 50..=232])
    }
    pub fn level(&self) -> bool {
        if count(self.pier, [480, 42, 800, 500]) > 0 {
            return false;
        }
        let far = [290, 42, 760, 148];
        let amount = ratio(self.ocean, far);
        if amount >= 0.30 {
            let dry = sand(self.ground);
            let coast = |x, y| self.g(x, y) == 2 || dry && self.g(x, y) == 3;
            let (h0, s0) = if dry || amount >= 0.60 {
                (95, 64)
            } else {
                (97, 128)
            };
            if share([420, 115, 760, 172], coast) >= 0.65
                && share([420, 165, 830, 278], coast) >= 0.55
                && thirds(far).into_iter().all(|r| {
                    share(r, |x, y| {
                        let [h, s, v] = hsv(self.frame, x, y);
                        self.ocean[y * 1280 + x] != 0
                            && (h0..=121).contains(&h)
                            && s >= s0
                            && (52..=227).contains(&v)
                    }) >= 0.24
                })
            {
                return true;
            }
        }
        if ratio(self.ocean, [380, 190, 900, 380]) < 0.10 {
            return false;
        }
        let (mut total, mut other, mut center, mut cols) = (0, 0, 0, 0);
        for x in 380..900 {
            let mut column = 0;
            for y in 190..380 {
                if self.ocean[y * 1280 + x] == 0
                    || matches!(hsv(self.frame, x, y), [92..=122, ..=115, 210..=255])
                {
                    continue;
                }
                total += 1;
                if self.g(x, y) == 0 {
                    other += 1
                } else {
                    column += 1
                }
            }
            if (490..790).contains(&x) {
                center += column
            }
            if column >= 12 {
                cols += 1
            }
        }
        other * 4 < total && center >= 4560 && cols >= 180
    }
    pub fn from_sand(&self) -> bool {
        if !sand(self.ground)
            || count(self.pier, [390, 8, 860, 500]) > 0
            || part(self.ground, [109, 35, 211, 98], |v| v >= 2) < 0.90
        {
            return false;
        }
        if thirds([109, 35, 211, 66])
            .into_iter()
            .all(|r| part(self.ground, r, |v| v == 2) >= 0.45)
        {
            return true;
        }
        let strip = [390, 8, 750, 115];
        share(strip, |x, y| self.sea(x, y) && self.g(x, y) == 1) >= 0.06
            && thirds(strip)
                .into_iter()
                .all(|r| share(r, |x, y| self.sea(x, y)) >= 0.08)
            && thirds([390, 115, 750, 260])
                .into_iter()
                .all(|r| share(r, |x, y| self.g(x, y) == 3) >= 0.75)
    }
    pub fn exit(&self, side: i8) -> bool {
        if side == 0 || !sand(self.ground) {
            return false;
        }
        let l = count(self.pier, [100, 45, 520, 465]);
        let r = count(self.pier, [760, 45, 1180, 465]);
        let (flank, other) = if side == 1 { (r, l) } else { (l, r) };
        if flank < 3200.max(2 * other)
            || count(self.pier, [520, 224, 760, 500]) > 0
            || snow(self.frame, 520, 220, 240, 100) > 0.25
            || thirds([520, 224, 760, 300])
                .into_iter()
                .any(|r| share(r, |x, y| self.g(x, y) == 3) < 0.75)
        {
            return false;
        }
        let mut near = 0;
        for x in 520..760 {
            let bottom = (8..224)
                .rev()
                .find(|&y| self.pier[1280 * y + x] != 0)
                .unwrap_or(0);
            let ok = ((bottom + 1).max(35)..224)
                .filter(|&y| self.sea(x, y) && self.g(x, y) == 1)
                .take(12)
                .count()
                == 12;
            if bottom > 0 && !ok {
                return false;
            }
            near += usize::from(ok && (540..740).contains(&x))
        }
        near >= 125
    }
    pub fn distant(&self) -> bool {
        if count(self.pier, [400, 45, 820, 500]) > 0
            || (90..300).any(|y| share([400, y, 820, y + 1], |x, y| self.g(x, y) == 3) >= 0.50)
            || thirds([400, 170, 820, 300])
                .into_iter()
                .any(|r| share(r, |x, y| self.g(x, y) == 2) < 0.80)
        {
            return false;
        }
        let water = |x, y| {
            self.ocean[y * 1280 + x] != 0
                && matches!(hsv(self.frame, x, y), [86..=117, 70..=255, 52..=232])
        };
        (45..180)
            .filter(|&y| share([400, y, 820, y + 1], water) > 0.60)
            .take(20)
            .count()
            == 20
            && self.ripples([400, 45, 820, 180], water)
    }
    pub fn sunset(&self) -> bool {
        if count(self.pier, [465, 6, 815, 500]) > 0
            || (85..280).any(|y| share([400, y, 820, y + 1], |x, y| self.g(x, y) == 3) >= 0.90)
        {
            return false;
        }
        let band = [400, 135, 820, 280];
        let shoal = |x, y| self.g(x, y) == 2;
        if share(band, shoal) < 0.65
            || thirds(band).into_iter().any(|r| share(r, shoal) < 0.45)
            || thirds([330, 6, 870, 156]).into_iter().any(|r| {
                share(r, |x, y| {
                    let [h, s, _] = hsv(self.frame, x, y);
                    !(4..=166).contains(&h) && s > 65
                }) >= 0.16
            })
        {
            return false;
        }
        let warm = |x, y| matches!(hsv(self.frame, x, y), [4..=24, 91..=255, 101..=255]);
        let strip = [400, 6, 760, 156];
        share(strip, warm) >= 0.58 && self.ripples(strip, warm)
    }
    fn ripples(&self, [l, t, r, b]: Area, water: impl Fn(usize, usize) -> bool) -> bool {
        let (w, h) = (r - l, b - t);
        let gray = self
            .cv
            .gray(&crop(self.frame, l as i32, t as i32, w as i32, h as i32), w);
        let v = |x, y| i32::from(gray[y * w + x]);
        let mut stripes = [0; 3];
        let (mut sx, mut sy, mut rows) = (0, 0, 0);
        // 3x3 Sobel with REFLECT_101 at the strip boundary.
        for y in 0..h {
            let a = y.abs_diff(1);
            let c = if y + 1 < h { y + 1 } else { y - 1 };
            let mut row = 0;
            for x in 0..w {
                let u = x.abs_diff(1);
                let z = if x + 1 < w { x + 1 } else { x - 1 };
                let dx = (v(z, a) + 2 * v(z, y) + v(z, c) - v(u, a) - 2 * v(u, y) - v(u, c)).abs();
                let dy = (v(u, c) + 2 * v(x, c) + v(z, c) - v(u, a) - 2 * v(x, a) - v(z, a)).abs();
                sx += dx;
                sy += dy;
                if dy > 12 && dy > 2 * dx && water(l + x, t + y) {
                    row += 1;
                    stripes[x * 3 / w] += 1
                }
            }
            rows += usize::from(row * 20 > w * 3);
        }
        sy as f64 > 1.65 * sx as f64 && rows >= 32 && stripes.into_iter().all(|n| n * 30 > w * h)
    }
}
