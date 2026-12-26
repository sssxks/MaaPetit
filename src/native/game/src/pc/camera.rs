//! Background translation in the 1280 × 720 aiming view.
const W: usize = 243;
const H: usize = 129;
const PX: usize = 36;
const PY: usize = 28;
const TW: usize = (W - 2 * PX) / 2;
const TH: usize = (H - 2 * PY) / 2;
const NX: usize = 2 * PX + 1;
const NY: usize = 2 * PY + 1;

#[derive(Default)]
pub struct AimCamera {
    previous: Vec<u8>,
    current: Vec<u8>,
    integral: Vec<[u32; 2]>,
    scores: Vec<f32>,
}

impl AimCamera {
    /// Screen translation in reference pixels since the previous valid BGR frame.
    pub fn observe(&mut self, bgr: &[u8]) -> [f64; 2] {
        if bgr.len() != 1280 * 720 * 3 {
            return [0.; 2];
        }
        self.current.resize(W * H, 0);
        prep(bgr, &mut self.current);
        let shift = if self.previous.is_empty() {
            [0.; 2]
        } else {
            estimate(
                &self.previous,
                &self.current,
                &mut self.integral,
                &mut self.scores,
            )
        };
        std::mem::swap(&mut self.previous, &mut self.current);
        shift
    }

    pub fn reset(&mut self) {
        self.previous.clear();
    }
}

// The crop [179, 115)..[1152, 633) has one extra column and two extra rows
// beyond a 4:1 reduction. Compute pixel overlaps in units of 1/dst pixel.
const fn weights<const N: usize>(source: usize) -> [[f32; 6]; N] {
    let mut table = [[0.; 6]; N];
    let mut i = 0;
    while i < N {
        let start = i * source % N;
        let mut j = 0;
        while j < 6 {
            let left = if j == 0 { start } else { j * N };
            let right = if (j + 1) * N < start + source {
                (j + 1) * N
            } else {
                start + source
            };
            table[i][j] = right.saturating_sub(left) as f32 / source as f32;
            j += 1;
        }
        i += 1;
    }
    table
}

fn prep(bgr: &[u8], gray: &mut [u8]) {
    static X: [[f32; 6]; W] = weights(973);
    static Y: [[f32; 6]; H] = weights(518);
    for (y, row) in gray.chunks_exact_mut(W).enumerate() {
        let mut sums = [[0f32; 3]; W];
        for (dy, &wy) in Y[y].iter().enumerate() {
            if wy == 0. {
                continue;
            }
            let start = ((115 + y * 518 / H + dy) * 1280 + 179) * 3;
            let src = &bgr[start..start + 973 * 3];
            for (x, sum) in sums.iter_mut().enumerate() {
                let p = &src[x * 12..][..15];
                let w = X[x];
                for c in 0..3 {
                    let value = p[c] as f32 * w[0]
                        + p[c + 3] as f32 * w[1]
                        + p[c + 6] as f32 * w[2]
                        + p[c + 9] as f32 * w[3]
                        + p[c + 12] as f32 * w[4];
                    sum[c] += value * wy;
                }
            }
        }
        for (pixel, sum) in row.iter_mut().zip(sums) {
            let [b, g, r] = sum.map(|v| v.round_ties_even() as u32);
            *pixel = ((3735 * b + 19235 * g + 9798 * r + 16384) >> 15) as u8;
        }
    }
}

fn moments(data: &[u8], width: usize, height: usize) -> [u32; 2] {
    let mut s = 0;
    let mut q = 0;
    for row in data.chunks(W).take(height) {
        for &p in &row[..width] {
            let v = u32::from(p);
            s += v;
            q += v * v;
        }
    }
    [s, q]
}

fn energy([sum, squares]: [u32; 2], n: usize) -> f64 {
    squares as f64 - (sum as f64).powi(2) / n as f64
}

const STRIDE: usize = W + 1;

fn integrate(image: &[u8], table: &mut Vec<[u32; 2]>) {
    table.resize(STRIDE * (H + 1), [0; 2]);
    for (y, row) in image.chunks_exact(W).enumerate() {
        let mut s = 0;
        let mut q = 0;
        for (x, &p) in row.iter().enumerate() {
            let i = y * STRIDE + x + 1;
            let v = p as u32;
            s += v;
            q += v * v;
            table[i + STRIDE] = [s + table[i][0], q + table[i][1]];
        }
    }
}

fn window(table: &[[u32; 2]], i: usize) -> [u32; 2] {
    let a = table[i];
    let b = table[i + TW];
    let c = table[i + TH * STRIDE];
    let d = table[i + TH * STRIDE + TW];
    std::array::from_fn(|k| (d[k] - c[k]) - (b[k] - a[k]))
}

fn dot(template: &[u8], search: &[u8]) -> i32 {
    let mut sum = 0;
    for (t, s) in template.chunks(W).zip(search.chunks(W)).take(TH) {
        for (&a, &b) in t[..TW].iter().zip(&s[..TW]) {
            sum += a as i32 * b as i32;
        }
    }
    sum
}

#[derive(Clone, Copy, Default)]
struct Vote {
    shift: [f64; 2],
    score: f32,
}

fn estimate(
    prev: &[u8],
    curr: &[u8],
    table: &mut Vec<[u32; 2]>,
    scores: &mut Vec<f32>,
) -> [f64; 2] {
    if [prev, curr]
        .iter()
        .any(|frame| energy(moments(frame, W, H), W * H) < 2.5 * 2.5 * (W * H) as f64)
    {
        return [0.; 2];
    }
    integrate(curr, table);
    scores.resize(NX * NY, 0.);
    let mut votes = [Vote::default(); 4];
    let mut count = 0;
    for sy in [0, H - 2 * PY - TH] {
        for sx in [0, W - 2 * PX - TW] {
            let template = &prev[(sy + PY) * W + sx + PX..];
            let stats = moments(template, TW, TH);
            let variance = energy(stats, TW * TH);
            if variance < 3.5 * 3.5 * (TW * TH) as f64 {
                continue;
            }
            let mean = stats[0] as f64 / (TW * TH) as f64;
            let norm = variance.sqrt();
            let mut best = 0;
            for y in 0..NY {
                for x in 0..NX {
                    let pixel = (sy + y) * W + sx + x;
                    let cross = dot(template, &curr[pixel..]);
                    let win = window(table, (sy + y) * STRIDE + sx + x);
                    let denom = energy(win, TW * TH).sqrt() * norm;
                    let i = y * NX + x;
                    scores[i] = if denom > 0. {
                        ((cross as f64 - mean * win[0] as f64) / denom).clamp(-1., 1.) as f32
                    } else {
                        0.
                    };
                    if scores[i] > scores[best] {
                        best = i;
                    }
                }
            }
            if scores[best] as f64 >= 0.62 {
                votes[count] = Vote {
                    shift: refine(scores, best),
                    score: scores[best],
                };
                count += 1;
            }
        }
    }
    consensus(&votes[..count])
}

fn refine(scores: &[f32], i: usize) -> [f64; 2] {
    let axis = |pos: usize, margin: usize, stride: usize| {
        let mut x = pos as f64 - margin as f64;
        if pos > 0 && pos < 2 * margin {
            let a = scores[i - stride] as f64;
            let b = scores[i] as f64;
            let c = scores[i + stride] as f64;
            let d = a - 2. * b + c;
            if d.abs() > 1e-6 {
                x += (0.5 * (a - c) / d).clamp(-0.5, 0.5);
            }
        }
        x * 4.
    };
    [axis(i % NX, PX, 1), axis(i / NX, PY, NX)]
}

fn median(votes: &[Vote]) -> [f64; 2] {
    std::array::from_fn(|axis| {
        let mut values = [0.; 4];
        for (v, vote) in values.iter_mut().zip(votes) {
            *v = vote.shift[axis];
        }
        let n = votes.len();
        values[..n].sort_unstable_by(f64::total_cmp);
        (values[(n - 1) / 2] + values[n / 2]) * 0.5
    })
}

fn consensus(votes: &[Vote]) -> [f64; 2] {
    let Some(mut best) = votes.first() else {
        return [0.; 2];
    };
    if votes.len() == 1 {
        return if best.score as f64 >= 0.75 {
            best.shift
        } else {
            [0.; 2]
        };
    }
    let [mx, my] = median(votes);
    let mut good = [Vote::default(); 4];
    let mut count = 0;
    for vote in votes {
        if vote.score > best.score {
            best = vote;
        }
        if (vote.shift[0] - mx).hypot(vote.shift[1] - my) <= 18. {
            good[count] = *vote;
            count += 1;
        }
    }
    if count >= 2 {
        median(&good[..count])
    } else if best.score as f64 >= 0.78 {
        best.shift
    } else {
        [0.; 2]
    }
}
