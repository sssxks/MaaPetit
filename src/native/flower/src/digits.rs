//! Read the quantity overlay on a normalized 80×80 inventory card.
use crate::vision::Frame;

const WIDTH: usize = 39;
const HEIGHT: usize = 18;
const AREA: usize = WIDTH * HEIGHT;
const GLYPH: usize = 8 * 12;

pub struct Digits {
    samples: Vec<([u8; GLYPH], u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Bounds {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

fn components(mut mask: [bool; AREA]) -> Vec<Bounds> {
    let mut boxes = vec![];
    let mut stack = vec![];
    for start in 0..AREA {
        if !mask[start] {
            continue;
        }
        mask[start] = false;
        stack.push(start);
        let (mut x0, y0) = (start % WIDTH, start / WIDTH);
        let (mut x1, mut y1) = (x0, y0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % WIDTH, i / WIDTH);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for r in y.saturating_sub(1)..=(y + 1).min(HEIGHT - 1) {
                for c in x.saturating_sub(1)..=(x + 1).min(WIDTH - 1) {
                    let j = r * WIDTH + c;
                    if std::mem::take(&mut mask[j]) {
                        stack.push(j);
                    }
                }
            }
        }
        let height = y1 - y0 + 1;
        if (9..=15).contains(&height) {
            boxes.push(Bounds {
                x: x0,
                y: y0,
                width: x1 - x0 + 1,
                height,
            });
        }
    }
    boxes.sort_unstable();
    boxes
}

/// Area resize of one channel. Preserve the two-tap area interpolation used
/// for narrow glyphs when either axis is enlarged.
fn sample(src: &[u8; AREA], b: Bounds) -> [u8; GLYPH] {
    let at = |x: usize, y: usize| i32::from(src[(b.y + y) * WIDTH + b.x + x]);
    if b.width < 8 || b.height < 12 {
        fn axis(i: usize, src: usize, dst: usize) -> (usize, usize, i32) {
            let a = i * src / dst;
            let weight = ((i + 1) * src).saturating_sub((a + 1) * dst);
            let fraction = ((weight % src) as f64 / src as f64 * 2048.).round_ties_even() as i32;
            (a, (a + 1).min(src - 1), fraction)
        }
        return std::array::from_fn(|i| {
            let (x0, x1, fx) = axis(i % 8, b.width, 8);
            let (y0, y1, fy) = axis(i / 8, b.height, 12);
            let row = |y| (at(x0, y) * (2048 - fx) + at(x1, y) * fx) >> 4;
            let top = (row(y0) * (2048 - fy)) >> 16;
            let bottom = (row(y1) * fy) >> 16;
            ((top + bottom + 2) >> 2) as u8
        });
    }
    fn area(i: usize, src: usize, dst: usize, value: impl Fn(usize) -> f32) -> f32 {
        let start = i * src;
        let end = start + src;
        (start / dst..end.div_ceil(dst))
            .map(|j| {
                let overlap = end.min((j + 1) * dst) - start.max(j * dst);
                value(j) * (overlap as f32 / src as f32)
            })
            .sum()
    }
    std::array::from_fn(|i| {
        area(i / 8, b.height, 12, |y| {
            area(i % 8, b.width, 8, |x| at(x, y) as f32)
        })
        .round_ties_even() as u8
    })
}

impl Digits {
    pub fn new(samples: &[u8], labels: &[u8]) -> Result<Self, &'static str> {
        let (glyphs, remainder) = samples.as_chunks::<GLYPH>();
        if !remainder.is_empty()
            || glyphs.len() != labels.len()
            || labels.iter().any(|&d| d > 9)
            || !(0..10).all(|d| labels.contains(&d))
        {
            return Err("expected labeled 8×12 digit samples covering 0–9");
        }
        Ok(Self {
            samples: glyphs.iter().copied().zip(labels.iter().copied()).collect(),
        })
    }

    fn digit(&self, pixels: &[u8; GLYPH]) -> Option<u8> {
        // Multiple examples of one digit are not competitors for the margin.
        let mut errors = [u32::MAX; 10];
        for (sample, label) in &self.samples {
            let error = sample
                .iter()
                .zip(pixels)
                .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                .sum();
            let best = &mut errors[usize::from(*label)];
            *best = (*best).min(error);
        }
        let index = (0..10).min_by_key(|&i| errors[i])?;
        let best = errors[index];
        errors[index] = u32::MAX;
        let other = errors.into_iter().min()?;
        (best <= 22 * GLYPH as u32 && other - best >= 2 * GLYPH as u32).then_some(index as u8)
    }

    pub fn count(&self, tile: &impl Frame) -> Option<u32> {
        if tile.size() != (80, 80) {
            return None;
        }
        let mut green = [0; AREA];
        let mut mask = [false; AREA];
        for i in 0..AREA {
            let [b, g, r] = tile.bgr(34 + i % WIDTH, 55 + i / WIDTH);
            green[i] = g;
            mask[i] =
                (126..=186).contains(&b) && (143..=206).contains(&g) && (149..=215).contains(&r);
        }
        let boxes = components(mask);
        let last = boxes.last()?;
        if !(52..=64).contains(&(2 * last.x + last.width)) {
            return None;
        }
        let mut total = 0u32;
        for b in boxes {
            let digit = self.digit(&sample(&green, b))?;
            total = total.checked_mul(10)?.checked_add(u32::from(digit))?;
        }
        (total > 0).then_some(total)
    }
}
