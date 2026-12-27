//! Outer edge of the tidal flats, measured in the 1280x720 reference view.
use super::super::cv::{Cv, AREA, NEAREST};
use super::{options::Direction, terrain::coverage};
pub(super) fn ratio(m: &[u8], rect: [usize; 4]) -> f64 {
    coverage(m, 1280, rect, |v| v != 0)
}
pub(super) fn count(m: &[u8], [l, t, r, b]: [usize; 4]) -> usize {
    m.chunks_exact(1280)
        .take(b)
        .skip(t)
        .map(|row| row[l..r].iter().filter(|&&p| p != 0).count())
        .sum()
}
pub(super) fn side(m: &[u8]) -> Option<Direction> {
    let l = ratio(m, [0, 110, 640, 600]);
    let r = ratio(m, [640, 110, 1280, 600]);
    (l.max(r) >= 0.04).then_some(if l >= r {
        Direction::Cw
    } else {
        Direction::Ccw
    })
}
pub(super) fn pier_hold(m: &[u8]) -> Option<u8> {
    if m.iter().filter(|&&v| v != 0).take(4000).count() < 4000 {
        return None;
    }
    let ahead = count(m, [230, 72, 1049, 439]);
    Some(
        if ahead >= 16000
            && (ahead >= 32000
                || count(m, [435, 115, 844, 439]) >= 6000
                || count(m, [473, 288, 806, 468]) >= 2500)
        {
            2
        } else {
            0
        },
    )
}
// Consume foreground pixels in 8-connected components. The queue doubles as
// the list of pixels for accepted components.
pub(super) fn components(mut image: Vec<u8>, w: usize, mut visit: impl FnMut(&[usize])) {
    let h = image.len() / w;
    let mut pixels = Vec::new();
    for start in 0..image.len() {
        if image[start] == 0 {
            continue;
        }
        image[start] = 0;
        pixels.clear();
        pixels.push(start);
        let mut at = 0;
        while at < pixels.len() {
            let i = pixels[at];
            at += 1;
            let (x, y) = (i % w, i / w);
            for row in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for col in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = row * w + col;
                    if image[j] != 0 {
                        image[j] = 0;
                        pixels.push(j)
                    }
                }
            }
        }
        visit(&pixels)
    }
}
// The packaged OpenCV evaluates a full grayscale neighbourhood per pixel.
// These masks are binary. Expand each foreground run into the same ellipse
// rows, clipping at the image boundary (the neutral morphology border).
pub(super) fn expand(mask: &[u8], w: usize, r: usize, passes: usize) -> Vec<u8> {
    let h = mask.len() / w;
    let widths: Vec<_> = (0..=r)
        .map(|dy| ((r * r - dy * dy) as f64).sqrt().round_ties_even() as usize)
        .collect();
    let mut src = mask.to_vec();
    let mut dst = vec![0u8; mask.len()];
    for _ in 0..passes {
        dst.fill(0);
        for (y, row) in src.chunks_exact(w).enumerate() {
            let mut x = 0;
            while x < w {
                if row[x] == 0 {
                    x += 1;
                    continue;
                }
                let left = x;
                while x < w && row[x] != 0 {
                    x += 1
                }
                for j in y.saturating_sub(r)..=(y + r).min(h - 1) {
                    let pad = widths[y.abs_diff(j)];
                    dst[j * w + left.saturating_sub(pad)..j * w + (x + pad).min(w)].fill(255);
                }
            }
        }
        std::mem::swap(&mut src, &mut dst);
    }
    src
}
fn invert(mut mask: Vec<u8>) -> Vec<u8> {
    for v in &mut mask {
        *v = !*v
    }
    mask
}
pub(super) fn surf(cv: &Cv, f: &[u8], ocean: &[u8], pier: &[u8]) -> Option<Vec<u8>> {
    if ocean.iter().filter(|&&v| v != 0).take(15000).count() < 15000 {
        return Some(ocean.to_vec());
    }
    let small = cv.resize(f, 1280, 3, (640, 360), AREA);
    let sea = cv.resize(ocean, 1280, 1, (640, 360), NEAREST);
    let mut foam = expand(&sea, 640, 16, 5);
    for (i, v) in foam.iter_mut().enumerate() {
        if *v == 0 {
            continue;
        }
        let x = i % 640;
        let y = i / 640;
        let [b, g, r] = std::array::from_fn(|c| small[3 * i + c] as i16);
        if b.max(g).max(r) < 175
            || r < 120
            || b - r < -10
            || g - r < -5
            || b - g < -18
            || pier[y * 2560 + x * 2] != 0
            || x.abs_diff(320).pow(2) + y.abs_diff(208).pow(2) <= 576
        {
            *v = 0
        }
    }
    if foam.iter().filter(|&&v| v != 0).take(400).count() < 400 {
        return Some(ocean.to_vec());
    }
    let mut union = invert(expand(&invert(expand(&foam, 640, 2, 1)), 640, 2, 1));
    for (v, &s) in union.iter_mut().zip(&sea) {
        *v |= s
    }
    let mut out = sea;
    components(union, 640, |group| {
        if group.iter().any(|&i| out[i] != 0) {
            for &i in group {
                out[i] = 255
            }
        }
    });
    Some(cv.resize(&out, 640, 1, (1280, 720), NEAREST))
}
type Pixel = [i32; 2];
struct Chain {
    pts: Vec<Pixel>,
    closed: bool,
}
fn chains(cv: &Cv, dist: &[f32], threshold: f32) -> Option<Vec<Chain>> {
    let safe = dist
        .iter()
        .map(|&d| u8::from(d >= threshold))
        .collect::<Vec<_>>();
    let mut paths = vec![];
    let border = |&[x, y]: &Pixel| !(3..=316).contains(&x) || !(3..=176).contains(&y);
    for mut pts in cv.contours(&safe, 320)? {
        if pts.len() < 12 {
            continue;
        }
        if let Some(i) = pts.iter().position(border) {
            pts.rotate_left(i);
            paths.extend(pts.split(border).filter(|p| p.len() >= 10).map(|p| Chain {
                pts: p.to_vec(),
                closed: false,
            }));
        } else {
            paths.push(Chain { pts, closed: true })
        }
    }
    if paths.iter().any(|p| p.pts.len() >= 16) {
        paths.retain(|p| p.pts.len() >= 16)
    }
    Some(paths)
}
fn delta(a: Pixel, b: Pixel) -> (f64, f64) {
    ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64)
}
impl Chain {
    fn orient(&mut self, dist: &[f32], side: Direction) {
        let n = self.pts.len();
        let step = (n / 4).clamp(2, 6);
        let mut votes = 0.;
        for i in (0..n).step_by((n / 12).max(1)) {
            let a = if self.closed {
                (i + n - step) % n
            } else {
                i.saturating_sub(step)
            };
            let b = if self.closed {
                (i + step) % n
            } else {
                (i + step).min(n - 1)
            };
            let (dx, dy) = delta(self.pts[a], self.pts[b]);
            let norm = dx.hypot(dy);
            if norm == 0. {
                continue;
            }
            let [x, y] = self.pts[i];
            let probe = |offset: f64| {
                let col = (x as f64 - dy / norm * offset).round_ties_even() as usize;
                let row = (y as f64 + dx / norm * offset).round_ties_even() as usize;
                dist[row * 320 + col]
            };
            votes += (probe(-3.) - probe(3.)) as f64;
        }
        if votes * (side.sea() as f64) < 0. {
            self.pts.reverse()
        }
    }
    fn bearing(&self, mut i: usize, look: f64) -> f64 {
        let n = self.pts.len();
        let mut length = 0.;
        for _ in 1..n {
            if length >= look * 0.25 || (!self.closed && i == n - 1) {
                break;
            }
            let next = (i + 1) % n;
            let (x, y) = delta(self.pts[i], self.pts[next]);
            length += x.hypot(y);
            i = next;
        }
        let (mut x, mut y) = delta([160, 105], self.pts[i]);
        if !self.closed && length < 7.5 {
            let (dx, dy) = delta(self.pts[i.saturating_sub(8)], self.pts[i]);
            let norm = dx.hypot(dy);
            if norm > 0. {
                x += dx / norm * (28. - length);
                y += dy / norm * (28. - length)
            }
        }
        x.atan2(-y).to_degrees()
    }
}
pub(super) fn plan(
    cv: &Cv,
    water: &[u8],
    side: Direction,
    pier: Option<&[u8]>,
    boost: bool,
) -> Option<f64> {
    let shrink = |m: &[u8]| cv.resize(m, 1280, 1, (320, 180), NEAREST);
    let mut border = vec![1u8; 320 * 180];
    let mut fallback = border.clone();
    components(shrink(water), 320, |g| {
        if g.len() < 250 {
            return;
        }
        let edge = g
            .iter()
            .any(|&i| i % 320 <= 1 || i % 320 >= 318 || i / 320 <= 1 || i / 320 >= 178);
        for &i in g {
            fallback[i] = 0;
            if edge {
                border[i] = 0
            }
        }
    });
    let mut free = if border.contains(&0) {
        border
    } else {
        fallback
    };
    if let Some(p) = pier {
        let mut clean = vec![0; free.len()];
        components(shrink(p), 320, |g| {
            if g.len() >= 75 {
                for &i in g {
                    clean[i] = 255
                }
            }
        });
        if clean.contains(&255) {
            for (v, p) in free.iter_mut().zip(expand(&clean, 320, 13, 1)) {
                if p != 0 {
                    *v = 0
                }
            }
        }
    }
    if !free.contains(&0) {
        return None;
    }
    let d = cv.distance(&free, 320)?;
    let offset = if boost { 30. } else { 13.75 };
    let mut paths = chains(cv, &d, offset)?;
    if paths.is_empty() {
        paths = chains(cv, &d, offset * 0.55)?
    }
    let (sq, i, path) = paths
        .into_iter()
        .map(|mut path| {
            path.orient(&d, side);
            let (sq, i) = path
                .pts
                .iter()
                .enumerate()
                .map(|(i, [x, y])| ((x - 160).pow(2) + (y - 105).pow(2), i))
                .min()
                .unwrap();
            (sq, i, path)
        })
        .min_by_key(|v| v.0)?;
    let look = if pier.is_some() { 135. } else { 165. };
    Some(path.bearing(
        i,
        (look - 0.35 * ((sq as f64).sqrt() * 4. - 100.).max(0.)).max(95.),
    ))
}
