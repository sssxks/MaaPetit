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
    step: [f64; 2],
    since_input: [f64; 2],
    since_shadow: [f64; 2],
}

impl AimCamera {
    /// Screen translation in pixels since the previous packed 1280 × 720 BGR frame.
    /// Invalid lengths return zero without discarding the previous valid frame.
    pub fn observe(&mut self, bgr: &[u8]) -> [f64; 2] {
        if bgr.len() != 1280 * 720 * 3 {
            self.step = [0.; 2];
            return self.step;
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
        self.step = shift;
        for (axis, delta) in shift.into_iter().enumerate() {
            self.since_input[axis] += delta;
            self.since_shadow[axis] += delta;
        }
        shift
    }

    pub fn last_step(&self) -> [f64; 2] {
        self.step
    }

    /// The mouse command and last associated shadow can be several frames apart.
    /// Measuring a response must not discard camera movement seen by the tracker.
    pub fn mark_move_origin(&mut self) {
        self.since_input = [0.; 2];
    }

    pub fn move_shift(&self) -> [f64; 2] {
        self.since_input
    }

    pub fn consume_fish_shift(&mut self) -> [f64; 2] {
        std::mem::take(&mut self.since_shadow)
    }

    pub fn reset(&mut self) {
        self.previous.clear();
        self.step = [0.; 2];
        self.since_input = [0.; 2];
        self.since_shadow = [0.; 2];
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

static X: [[f32; 6]; W] = weights(973);
static Y: [[f32; 6]; H] = weights(518);

// Include one extra byte after the last BGR triple for four-lane loads.
// The right crop edge is 128 pixels inside the source frame.
fn source_rows(bgr: &[u8], y: usize) -> impl Iterator<Item = (&[u8], f32)> {
    Y[y].iter()
        .copied()
        .enumerate()
        .take_while(|&(_, w)| w > 0.)
        .map(move |(dy, w)| {
            let start = ((115 + y * 518 / H + dy) * 1280 + 179) * 3;
            (&bgr[start..start + 973 * 3 + 1], w)
        })
}

fn prep(bgr: &[u8], gray: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("sse4.1") {
        // SAFETY: SSE4.1 is available on this CPU.
        return unsafe { prep_sse(bgr, gray) };
    }
    prep_scalar(bgr, gray)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
fn prep_sse(bgr: &[u8], gray: &mut [u8]) {
    use std::arch::x86_64::*;
    for (y, row) in gray.as_chunks_mut::<W>().0.iter_mut().enumerate() {
        let mut sums = [_mm_setzero_ps(); W];
        for (src, wy) in source_rows(bgr, y) {
            for (x, sum) in sums.iter_mut().enumerate() {
                let p = &src[x * 12..][..16];
                let sample = |i: usize| {
                    let bytes = i32::from_ne_bytes(p[3 * i..3 * i + 4].try_into().unwrap());
                    let bgr = _mm_cvtepi32_ps(_mm_cvtepu8_epi32(_mm_cvtsi32_si128(bytes)));
                    _mm_mul_ps(bgr, _mm_set1_ps(X[x][i]))
                };
                let mut v = sample(0);
                for i in 1..5 {
                    v = _mm_add_ps(v, sample(i));
                }
                *sum = _mm_add_ps(*sum, _mm_mul_ps(v, _mm_set1_ps(wy)));
            }
        }
        for (pixel, v) in row.iter_mut().zip(sums) {
            let channels = _mm_cvtps_epi32(v);
            let pairs = _mm_madd_epi16(
                _mm_packs_epi32(channels, channels),
                _mm_setr_epi16(3735, 19235, 9798, 0, 0, 0, 0, 0),
            );
            *pixel = ((_mm_cvtsi128_si32(_mm_add_epi32(pairs, _mm_srli_si128::<4>(pairs))) + 16384)
                >> 15) as u8;
        }
    }
}

fn prep_scalar(bgr: &[u8], gray: &mut [u8]) {
    for (y, row) in gray.as_chunks_mut::<W>().0.iter_mut().enumerate() {
        let mut sums = [[0f32; 3]; W];
        for (src, wy) in source_rows(bgr, y) {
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

// Sum of squared deviations. Even the full crop's squared pixels fit u32.
fn energy([sum, squares]: [u32; 2], n: usize) -> f64 {
    squares as f64 - (sum as f64).powi(2) / n as f64
}

const STRIDE: usize = W + 1;

fn integrate(image: &[u8], table: &mut Vec<[u32; 2]>) {
    table.resize(STRIDE * (H + 1), [0; 2]);
    for (y, row) in image.as_chunks::<W>().0.iter().enumerate() {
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
            sum += (a as i32 - 128) * b as i32;
        }
    }
    sum
}

// All kernels subtract 128 from the template. It then fits in a signed
// byte for VPDPBUSD, and the same offset cancels in the covariance.
fn correlate(template: &[u8], search: &[u8], products: &mut [i32; NX * NY]) {
    assert!(template.len() >= (TH - 1) * W + TW);
    assert!(search.len() >= (TH + NY - 2) * W + TW + NX - 1);
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx512vnni") && is_x86_feature_detected!("avx512bw") {
            // SAFETY: CPU features and both strided extents checked above.
            return unsafe { x86::vnni(template, search, products) };
        }
        if is_x86_feature_detected!("avx2") {
            // SAFETY: same bounds as above, AVX2 supported.
            return unsafe { x86::avx2(template, search, products) };
        }
    }
    for (i, product) in products.iter_mut().enumerate() {
        *product = dot(template, &search[i / NX * W + i % NX..]);
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::*;
    use std::arch::x86_64::*;

    // Reuse each template load across independent accumulators. Overlap the
    // last block so even the right edge has a fixed trip count and no overread.
    const BLOCK: usize = 6;
    const _: () = assert!(TW == 85 && NX >= BLOCK);

    #[target_feature(enable = "avx512vnni,avx512bw")]
    pub(super) unsafe fn vnni(template: &[u8], search: &[u8], products: &mut [i32; NX * NY]) {
        const TAIL: u64 = (1 << (TW - 64)) - 1;
        let bias = _mm512_set1_epi8(-128);
        for (y, row) in products.as_chunks_mut::<NX>().0.iter_mut().enumerate() {
            for block in 0..NX.div_ceil(BLOCK) {
                let x = (block * BLOCK).min(NX - BLOCK);
                let out = &mut row[x..x + BLOCK];
                let mut acc = [_mm512_setzero_si512(); BLOCK];
                for r in 0..TH {
                    // SAFETY: caller checked both extents. Each row reads 64
                    // bytes then exactly TW-64 enabled lanes, including at x=NX-1.
                    unsafe {
                        let t = template.as_ptr().add(r * W);
                        let a = _mm512_xor_si512(_mm512_loadu_si512(t.cast()), bias);
                        let b =
                            _mm512_xor_si512(_mm512_maskz_loadu_epi8(TAIL, t.add(64).cast()), bias);
                        for (j, sum) in acc.iter_mut().enumerate() {
                            let p = search.as_ptr().add((y + r) * W + x + j);
                            *sum = _mm512_dpbusd_epi32(*sum, _mm512_loadu_si512(p.cast()), a);
                            *sum = _mm512_dpbusd_epi32(
                                *sum,
                                _mm512_maskz_loadu_epi8(TAIL, p.add(64).cast()),
                                b,
                            );
                        }
                    }
                }
                for (dst, v) in out.iter_mut().zip(acc) {
                    *dst = _mm512_reduce_add_epi32(v);
                }
            }
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn avx2(template: &[u8], search: &[u8], products: &mut [i32; NX * NY]) {
        let bias = _mm256_set1_epi16(128);
        let mask = _mm256_setr_epi16(0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -1, -1, -1, -1, -1);
        for (y, row) in products.as_chunks_mut::<NX>().0.iter_mut().enumerate() {
            for block in 0..NX.div_ceil(BLOCK) {
                let x = (block * BLOCK).min(NX - BLOCK);
                let out = &mut row[x..x + BLOCK];
                let mut acc = [_mm256_setzero_si256(); BLOCK];
                for r in 0..TH {
                    for offset in [0, 16, 32, 48, 64, TW - 16] {
                        // SAFETY: each load stays in the checked 85-byte row.
                        // Mask the overlap in the last 16 bytes of the template.
                        unsafe {
                            let t = template.as_ptr().add(r * W + offset);
                            let mut a = _mm256_sub_epi16(
                                _mm256_cvtepu8_epi16(_mm_loadu_si128(t.cast())),
                                bias,
                            );
                            if offset == TW - 16 {
                                a = _mm256_and_si256(a, mask);
                            }
                            for (j, sum) in acc.iter_mut().enumerate() {
                                let p = search.as_ptr().add((y + r) * W + x + j + offset);
                                let b = _mm256_cvtepu8_epi16(_mm_loadu_si128(p.cast()));
                                *sum = _mm256_add_epi32(*sum, _mm256_madd_epi16(a, b));
                            }
                        }
                    }
                }
                for (dst, v) in out.iter_mut().zip(acc) {
                    let halves =
                        _mm_add_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
                    let pairs = _mm_hadd_epi32(halves, halves);
                    *dst = _mm_cvtsi128_si32(_mm_hadd_epi32(pairs, pairs));
                }
            }
        }
    }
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
    // Each search begins PX/PY before its template. Anchor the far two
    // edges independently because the crop has odd dimensions.
    for sy in [0, H - 2 * PY - TH] {
        for sx in [0, W - 2 * PX - TW] {
            let template = &prev[(sy + PY) * W + sx + PX..];
            let stats = moments(template, TW, TH);
            let template_energy = energy(stats, TW * TH);
            if template_energy < 3.5 * 3.5 * (TW * TH) as f64 {
                continue;
            }
            let mean = stats[0] as f64 / (TW * TH) as f64 - 128.;
            let norm = template_energy.sqrt();
            let mut products = [0; NX * NY];
            correlate(template, &curr[sy * W + sx..], &mut products);
            // TM_CCOEFF_NORMED. Keep row-major order and the first maximum.
            let mut best = 0;
            for y in 0..NY {
                for x in 0..NX {
                    let cross = products[y * NX + x];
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
            if scores[best] as f64 >= 0.62 && isolated_peak(scores, best) {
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

// On a repeating pattern several copies of the template can tie. The
// winning index then depends on floating-point reduction order. Reject a
// rival outside the 18 px consensus radius, not a flat subpixel peak.
fn isolated_peak(scores: &[f32], best: usize) -> bool {
    let threshold = scores[best] - 1e-6;
    !scores.iter().enumerate().any(|(i, &score)| {
        if score < threshold {
            return false;
        }
        let dx = (i % NX).abs_diff(best % NX);
        let dy = (i / NX).abs_diff(best / NX);
        (dx * dx + dy * dy) * 16 > 18 * 18
    })
}

fn refine(scores: &[f32], i: usize) -> [f64; 2] {
    let axis = |pos: usize, margin: usize, stride: usize| {
        let mut x = pos as f64;
        if pos > 0 && pos < 2 * margin {
            let a = scores[i - stride] as f64;
            let b = scores[i] as f64;
            let c = scores[i + stride] as f64;
            let d = a - 2. * b + c;
            if d.abs() > 1e-6 {
                x += (0.5 * (a - c) / d).clamp(-0.5, 0.5);
            }
        }
        (x - margin as f64) * 4.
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
    } else if best.score as f64 >= 0.78
        && !votes.iter().any(|v| {
            best.score - v.score <= 1e-6
                && (v.shift[0] - best.shift[0]).hypot(v.shift[1] - best.shift[1]) > 18.
        })
    {
        best.shift
    } else {
        [0.; 2]
    }
}

#[test]
fn correlation_matches_signed_dot_at_every_search_offset() {
    let mut state = 1u32;
    let mut pixels = |len| {
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect::<Vec<_>>()
    };
    let template = pixels((TH - 1) * W + TW);
    let search = pixels((TH + NY - 2) * W + TW + NX - 1);
    let mut products = [0; NX * NY];
    correlate(&template, &search, &mut products);
    for (i, product) in products.into_iter().enumerate() {
        assert_eq!(
            product,
            dot(&template, &search[i / NX * W + i % NX..]),
            "offset {i}"
        );
    }
}

#[test]
fn observe_matches_opencv_on_translated_bgr() {
    let frame: Vec<u8> = (0u32..1280 * 720 * 3)
        .map(|i| {
            let x = i.wrapping_mul(0x9e3779b9);
            ((x ^ (x >> 16)).wrapping_mul(0x045d9f3b) >> 24) as u8
        })
        .collect();
    let mut shifted = frame.clone();
    shifted.rotate_left(40 * 1280 * 3);
    for row in shifted.as_chunks_mut::<{ 1280 * 3 }>().0 {
        row.rotate_right(28 * 3);
    }
    let mut camera = AimCamera::default();
    assert_eq!(camera.observe(&frame), [0.; 2]);
    assert_eq!(camera.observe(&frame[1..]), [0.; 2]);
    let [dx, dy] = camera.observe(&shifted);
    // OpenCV 4.10 INTER_AREA, BGR2GRAY and TM_CCOEFF_NORMED.
    assert!(
        (dx - 27.986407).abs() < 0.001 && (dy + 39.961331).abs() < 0.001,
        "{dx}, {dy}"
    );
    assert_eq!(camera.move_shift(), [dx, dy]);
    camera.mark_move_origin();
    let [u, v] = camera.observe(&frame);
    assert_eq!(camera.move_shift(), [u, v]);
    assert_eq!(camera.consume_fish_shift(), [dx + u, dy + v]);
    assert_eq!(camera.consume_fish_shift(), [0.; 2]);
    assert_eq!(camera.move_shift(), [u, v]);
    camera.reset();
    assert_eq!(camera.move_shift(), [0.; 2]);
    assert_eq!(camera.observe(&frame), [0.; 2]);
    assert_eq!(camera.observe(&vec![128; frame.len()]), [0.; 2]);
}

#[test]
fn votes_filter_outliers_before_falling_back_to_a_unique_best_match() {
    let vote = |x, y, score| Vote {
        shift: [x, y],
        score,
    };
    let a = vote(2., 4., 0.75);
    let b = vote(38., 4., 0.70);
    assert_eq!(consensus(&[a]), a.shift);
    assert_eq!(consensus(&[b]), [0.; 2]);
    assert_eq!(consensus(&[a, b]), [20., 4.]); // exactly 18 from the median
    assert_eq!(consensus(&[a, vote(38., 5., 0.77)]), [0.; 2]);
    let far = vote(-60., -80., 0.8);
    assert_eq!(consensus(&[far, vote(90., 50., 0.79)]), far.shift);
    assert_eq!(consensus(&[far, vote(90., 50., 0.8)]), [0.; 2]);
    assert_eq!(
        consensus(&[a, far, vote(4., 0., 0.68), vote(8., 2., 0.73)]),
        [4., 2.]
    );
}

#[test]
fn a_periodic_background_does_not_train_an_arbitrary_pan() {
    let tile = |offset| {
        (0..W * H)
            .map(|i| {
                let col = (i % W + offset) % 17;
                let row = (i / W) % 13;
                ((col * row + 107 * col + 53 * row) % 251) as u8
            })
            .collect::<Vec<_>>()
    };
    let [prev, curr] = [0usize, 2].map(tile);
    assert_eq!(estimate(&prev, &curr, &mut vec![], &mut vec![]), [0.; 2]);
}

#[test]
fn peak_interpolation_skips_edges_and_flat_axes() {
    let mut scores = [0f32; NX * NY];
    let i = PY * NX;
    scores[i] = 1.;
    scores[i + NX] = 0.5;
    let [x, y] = refine(&scores, i);
    assert_eq!(x, -144.);
    assert!((y - 4. / 6.).abs() < 1e-12);
    scores[i - NX] = 1.;
    scores[i + NX] = 1. - f32::EPSILON;
    assert_eq!(refine(&scores, i), [-144., 0.]);
}
