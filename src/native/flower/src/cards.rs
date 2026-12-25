//! Inventory detection on normalized 80 × 80 cards. Atlas order determines
//! species and growth stage: each bud immediately precedes its bloom.
use crate::vision::Frame;

const ICON: usize = 32;
const WIDTH: usize = 24;
const HEIGHT: usize = 23;
const CHANNELS: usize = 3;
const ROW: usize = WIDTH * CHANNELS;
const N: usize = HEIGHT * ROW;
const BLOCKS: usize = WIDTH.div_ceil(4) * HEIGHT.div_ceil(4) * CHANNELS;
const MIN_SCORE: f64 = 0.90;
const MIN_GAP: f64 = 0.012;

pub struct Atlas {
    icons: Vec<Features>,
}

struct Features {
    values: [i16; N],
    energy: u64,
    sums: [i32; BLOCKS],
}

impl Features {
    fn new(mut pixel: impl FnMut(usize, usize) -> [u8; 3]) -> Self {
        let mut values = [0; N];
        for (i, bgr) in values.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            // Ignore the count overlay. Multiply the original chroma emphasis
            // v + 1.2*(v - mean(v)) by five to keep integral coefficients.
            let [b, g, r] = pixel(i % WIDTH + 4, i / WIDTH + 3).map(i16::from);
            let channels = [b - 75, g - 83, r - 90];
            let common = 2 * channels.iter().sum::<i16>();
            bgr.copy_from_slice(&channels.map(|v| 11 * v - common));
        }
        let energy = squared_distance(&values, &[0; N]);
        let mut sums = [0; BLOCKS];
        for (i, px) in values.as_chunks::<3>().0.iter().enumerate() {
            let block = (i / WIDTH / 4) * (WIDTH / 4) + (i % WIDTH) / 4;
            for j in 0..3 {
                sums[block * 3 + j] += i32::from(px[j]);
            }
        }
        Self {
            values,
            energy,
            sums,
        }
    }

    // Cauchy-Schwarz on each disjoint 4×4 block:
    // (sum of differences)² <= 16 * sum of squared differences.
    // The last row of shorter blocks also satisfies this inequality.
    fn lower_bound(&self, other: &Self) -> f64 {
        let total: u64 = self
            .sums
            .iter()
            .zip(&other.sums)
            .map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2))
            .sum();
        total as f64 / 16.0
    }
}

fn squared_distance(a: &[i16; N], b: &[i16; N]) -> u64 {
    // Each difference is at most 3315. A lane accumulates 207 terms, well
    // inside u32; the combined squared distance can exceed u32.
    let mut lanes = [0u32; 8];
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for k in 0..8 {
            let d = i32::from(a[k]) - i32::from(b[k]);
            lanes[k] += (d * d) as u32;
        }
    }
    lanes.into_iter().map(u64::from).sum()
}

// In units of 1/32 pixel an output footprint is exactly 69 units wide.
// At most four source pixels overlap it. No intermediate rounding is needed.
#[derive(Clone, Copy)]
struct Tap {
    start: usize,
    weight: [u16; 4],
}

const fn taps() -> [Tap; ICON] {
    let mut result = [Tap {
        start: 0,
        weight: [0; 4],
    }; ICON];
    let mut i = 0;
    while i < ICON {
        let left = i * 69;
        let first = left / ICON;
        result[i].start = first;
        let mut k = 0;
        while k < 4 {
            let a = (first + k) * ICON;
            let b = a + ICON;
            let lo = if a > left { a } else { left };
            let hi = if b < left + 69 { b } else { left + 69 };
            result[i].weight[k] = hi.saturating_sub(lo) as u16;
            k += 1;
        }
        i += 1;
    }
    result
}

const TAPS: [Tap; ICON] = taps();

fn candidates(tile: &impl Frame, mut score: impl FnMut(Features)) {
    // All eight vertical translations use the same horizontal area sums.
    let mut horizontal = vec![[0u16; ROW]; 80];
    // Centered artwork is common. Visiting it first gives a useful lower
    // bound on the best score early, without changing the search area.
    for left in [5, 6, 4, 7, 3, 8, 2, 9, 1, 10] {
        for (y, row) in horizontal.iter_mut().enumerate() {
            for (dst, tap) in row
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(&TAPS[4..4 + WIDTH])
            {
                let mut sum = [0u16; 3];
                for (dx, &weight) in tap.weight.iter().enumerate() {
                    let px = tile.bgr(left + tap.start + dx, y);
                    for k in 0..3 {
                        sum[k] += u16::from(px[k]) * weight;
                    }
                }
                dst.copy_from_slice(&sum);
            }
        }
        for top in [6, 5, 7, 4, 8, 3, 9, 2] {
            score(Features::new(|x, y| {
                let tap = TAPS[y];
                let start = top + tap.start;
                let offset = (x - 4) * 3;
                std::array::from_fn(|k| {
                    let mut sum = 0;
                    for (dy, &weight) in tap.weight.iter().enumerate() {
                        sum += u32::from(horizontal[start + dy][offset + k]) * u32::from(weight);
                    }
                    ((sum + 2380) / 4761) as u8
                })
            }));
        }
    }
}

impl Atlas {
    pub fn new(bgr: &[u8]) -> Result<Self, &'static str> {
        const BYTES: usize = ICON * ICON * CHANNELS;
        if bgr.is_empty() || !bgr.len().is_multiple_of(2 * BYTES) {
            return Err("expected bud and bloom pairs of 32×32 BGR icons");
        }
        let icons = bgr
            .as_chunks::<BYTES>()
            .0
            .iter()
            .map(|icon| {
                Features::new(|x, y| {
                    let i = (y * ICON + x) * 3;
                    [icon[i], icon[i + 1], icon[i + 2]]
                })
            })
            .collect();
        Ok(Self { icons })
    }

    pub fn icon_count(&self) -> usize {
        self.icons.len()
    }

    pub fn identify(&self, tile: &impl Frame) -> Option<usize> {
        if tile.size() != (80, 80) {
            return None;
        }
        let mut scores = vec![0f64; self.icons.len()];
        let mut leading = MIN_SCORE;
        candidates(tile, |candidate| {
            for (best, icon) in scores.iter_mut().zip(&self.icons) {
                let energy = candidate.energy + icon.energy;
                if energy == 0 {
                    continue;
                }
                // A challenger can still veto a win by narrowing the gap.
                // Discard only when even its best possible score cannot do that.
                let cutoff = best.max(leading - MIN_GAP);
                if candidate.lower_bound(icon) > (1. - cutoff) * energy as f64 {
                    continue;
                }
                // 2<a,b> / (|a|²+|b|²) = 1 - |a-b|² / (|a|²+|b|²).
                let error = squared_distance(&candidate.values, &icon.values);
                *best = best.max(1. - error as f64 / energy as f64);
                leading = leading.max(*best);
            }
        });
        let (mut best, mut second, mut winner) = (0., 0f64, 0);
        for (i, s) in scores.into_iter().enumerate() {
            if s > best {
                second = best;
                best = s;
                winner = i;
            } else {
                second = second.max(s);
            }
        }
        (best >= MIN_SCORE && best - second >= MIN_GAP).then_some(winner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Flat([u8; 3]);
    impl Frame for Flat {
        fn size(&self) -> (usize, usize) {
            (80, 80)
        }
        fn bgr(&self, _: usize, _: usize) -> [u8; 3] {
            self.0
        }
    }

    #[test]
    fn a_close_second_still_vetoes_an_exact_match() {
        let tile = Flat([120, 180, 45]);
        let atlas = |other: [u8; 3]| {
            Atlas::new(&[tile.0.repeat(1024), other.repeat(1024)].concat()).unwrap()
        };
        assert_eq!(atlas([119, 178, 43]).identify(&tile), None);
        assert_eq!(atlas([0, 10, 240]).identify(&tile), Some(0));
    }

    #[test]
    fn lower_bound_holds_for_opposite_colors_and_the_short_block_row() {
        let left = Features::new(|_, _| [0, 255, 255]);
        let right = Features::new(|_, _| [255, 0, 0]);
        let full = squared_distance(&left.values, &right.values);
        let exact: u64 = left
            .values
            .iter()
            .zip(right.values)
            .map(|(&a, b)| u64::from(a.abs_diff(b)).pow(2))
            .sum();
        assert_eq!(full, exact);
        assert!(left.lower_bound(&right) <= exact as f64);
    }
}
