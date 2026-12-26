use super::detect::Pixels;

fn sample<const N: usize>(
    [x, y, w, h]: [usize; 4],
    cols: usize,
    value: impl Fn(usize, usize) -> u8,
) -> [u8; N] {
    let rows = N / cols;
    std::array::from_fn(|i| {
        let (cx, cy) = (i % cols, i / cols);
        let (l, t) = (x + cx * w / cols, y + cy * h / rows);
        let (r, b) = (
            (x + (cx + 1) * w / cols).max(l + 1),
            (y + (cy + 1) * h / rows).max(t + 1),
        );
        let mut sum = 0;
        for y in t..b {
            for x in l..r {
                sum += usize::from(value(x, y));
            }
        }
        (sum / ((r - l) * (b - t))) as u8
    })
}

pub(super) type Menu = [u8; 48 * 32];

pub(super) fn menu(pixels: &Pixels, rect: [usize; 4]) -> Menu {
    sample(rect, 48, |x, y| {
        let [b, g, r] = pixels[y * 1280 + x].map(u32::from);
        ((29 * b + 150 * g + 77 * r) >> 8) as u8
    })
}

pub(super) fn changed(a: &[u8], b: &[u8]) -> bool {
    let mut total = 0;
    let mut different = 0;
    for (x, y) in a.iter().zip(b) {
        let d = x.abs_diff(*y);
        total += usize::from(d);
        different += usize::from(d >= 12);
    }
    different >= 6 || total * 2 >= 7 * a.len()
}

struct Shape {
    w: usize,
    h: usize,
    data: [u8; 48 * 16],
}

impl Shape {
    // Allow a shrinking or fading copy of the same text during the closing animation.
    fn same(&self, other: &Self) -> bool {
        let x = self.w as f64 / other.w as f64;
        let y = self.h as f64 / other.h as f64;
        if !(0.92..=1.08).contains(&x) || !(0.92..=1.08).contains(&y) || (x - y).abs() > 0.05 {
            return false;
        }
        let (mut a, mut b, mut ab, mut aa, mut bb) = (0i64, 0i64, 0i64, 0i64, 0i64);
        for (&x, &y) in self.data.iter().zip(&other.data) {
            let (x, y) = (i64::from(x), i64::from(y));
            a += x;
            b += y;
            aa += x * x;
            bb += y * y;
            ab += x * y;
        }
        let n = self.data.len() as i64;
        let covariance = n * ab - a * b;
        covariance > 0
            && (covariance as f64).powi(2)
                >= 0.95 * 0.95 * (n * aa - a * a) as f64 * (n * bb - b * b) as f64
    }
}

pub(super) struct Line {
    grid: [u8; 64 * 16],
    shape: Option<Shape>,
}

impl Line {
    pub(super) fn read(pixels: &Pixels) -> Self {
        const W: usize = 530;
        const H: usize = 128;
        let pixel = |x: usize, y: usize| pixels[(540 + y) * 1280 + 370 + x];
        let mut hist = [[0usize; 256]; 3];
        for y in (0..H).step_by(4) {
            for x in (0..W).step_by(4) {
                for (h, v) in hist.iter_mut().zip(pixel(x, y)) {
                    h[v as usize] += 1;
                }
            }
        }
        let bg = hist.map(|channel| {
            let mut n = 0;
            channel
                .iter()
                .position(|v| {
                    n += v;
                    n > W.div_ceil(4) * H.div_ceil(4) / 2
                })
                .unwrap() as u8
        });
        let mut peak = 1;
        let mut ink = Vec::with_capacity(W * H);
        for y in 0..H {
            for x in 0..W {
                let [b, g, r] = pixel(x, y);
                let v = b
                    .abs_diff(bg[0])
                    .max(g.abs_diff(bg[1]))
                    .max(r.abs_diff(bg[2]))
                    .saturating_sub(30);
                ink.push(v);
                peak = peak.max(v);
            }
        }
        let threshold = ((u16::from(peak) * 15 / 100) as u8).max(10);
        let (mut l, mut t, mut r, mut b, mut n) = (W, H, 0, 0, 0);
        for (i, v) in ink.iter_mut().enumerate() {
            if *v >= threshold {
                n += 1;
                l = l.min(i % W);
                t = t.min(i / W);
                r = r.max(i % W + 1);
                b = b.max(i / W + 1);
            }
            *v = (u16::from(*v) * 255 / u16::from(peak)) as u8;
        }
        let at = |x: usize, y: usize| ink[y * W + x];
        Self {
            grid: sample([0, 0, W, H], 64, at),
            shape: (n >= 12).then(|| Shape {
                w: r - l,
                h: b - t,
                data: sample([l, t, r - l, b - t], 48, at),
            }),
        }
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        !changed(&self.grid, &other.grid)
            || self
                .shape
                .as_ref()
                .zip(other.shape.as_ref())
                .is_some_and(|(a, b)| a.same(b))
    }
}

#[test]
fn closing_translation_does_not_create_another_line() {
    let line = |x: usize, n: usize| {
        let mut p = vec![[212, 234, 236]; 1280 * 720];
        for i in 0..n {
            for y in 580..605 {
                let start = y * 1280 + x + i * 12;
                p[start..start + 7].fill([20; 3]);
            }
        }
        Line::read(&p)
    };
    assert!(line(400, 18).same(&line(405, 18)));
    assert!(!line(400, 18).same(&line(400, 22)));
}
