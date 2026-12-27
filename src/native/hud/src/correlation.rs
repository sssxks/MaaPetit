//! Normalized gray and BGR template matching for desktop HUD icons. Per-channel
//! means and the total squared norm are shared by all icon scales.
type Moments = [u32; 4];

pub(super) struct Surface<const C: usize = 3> {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    sums: Vec<Moments>,
}

pub(super) struct Pattern<const C: usize = 3> {
    pixels: Vec<u8>,
    pub(super) width: usize,
    pub(super) height: usize,
    sums: Moments,
    energy: f64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Peak {
    pub(super) x: usize,
    pub(super) y: usize,
    pub(super) cc: f64,
    pub(super) similarity: f64,
}

fn accumulate<const C: usize>(row: &mut Moments, pixel: &[u8; C]) {
    for (i, channel) in pixel.iter().enumerate() {
        let v = u32::from(*channel);
        row[i] += v;
        row[3] += v * v;
    }
}

fn energy([b, g, r, sq]: Moments, n: u32) -> f64 {
    let [b, g, r, sq] = [b, g, r, sq].map(i64::from);
    (sq * i64::from(n) - b * b - g * g - r * r) as f64
}

impl<const C: usize> Pattern<C> {
    pub fn new(samples: &[u8], width: usize) -> Option<Self> {
        if !(1..=64).contains(&width)
            || !matches!(C, 1 | 3)
            || !samples.len().is_multiple_of(C * width)
        {
            return None;
        }
        let height = samples.len() / (C * width);
        if !(1..=64).contains(&height) {
            return None;
        }
        let mut sums = [0; 4];
        for p in samples.as_chunks::<C>().0 {
            accumulate(&mut sums, p);
        }
        let energy = energy(sums, (width * height) as u32);
        if energy == 0. {
            return None;
        }
        let stride = (width * C).next_multiple_of(64);
        let mut pixels = vec![0; stride * height];
        // Subtract 128 from template bytes for unsigned-by-signed VNNI.
        // The same shift is removed from the mean in the covariance.
        for (input, output) in samples
            .chunks_exact(width * C)
            .zip(pixels.chunks_mut(stride))
        {
            for (a, &b) in output.iter_mut().zip(input) {
                *a = b ^ 128;
            }
        }
        Some(Self {
            pixels,
            width,
            height,
            sums,
            energy,
        })
    }
}

impl<const C: usize> Surface<C> {
    pub fn new(mut pixels: Vec<u8>, width: usize) -> Option<Self> {
        if !(1..=4096).contains(&width)
            || !matches!(C, 1 | 3)
            || !pixels.len().is_multiple_of(C * width)
        {
            return None;
        }
        let height = pixels.len() / (C * width);
        if !(1..=4096).contains(&height) {
            return None;
        }
        let stride = width + 1;
        let mut sums = vec![[0; 4]; stride * (height + 1)];
        for (y, line) in pixels.as_chunks::<C>().0.chunks_exact(width).enumerate() {
            let mut row = [0; 4];
            let (prev, next) = sums.split_at_mut((y + 1) * stride);
            for (x, p) in line.iter().enumerate() {
                accumulate(&mut row, p);
                let top = prev[y * stride + x + 1];
                // Modular differences are exact for patches up to 64×64.
                next[x + 1] = std::array::from_fn(|i| row[i].wrapping_add(top[i]));
            }
        }
        pixels.resize(pixels.len() + 64, 0);
        Some(Self {
            pixels,
            width,
            height,
            sums,
        })
    }

    #[inline]
    fn rect(&self, i: usize, w: usize, dy: usize) -> Moments {
        let a = self.sums[i];
        let b = self.sums[i + w];
        let c = self.sums[i + dy];
        let d = self.sums[i + dy + w];
        std::array::from_fn(|k| {
            d[k].wrapping_sub(c[k])
                .wrapping_sub(b[k])
                .wrapping_add(a[k])
        })
    }

    pub fn peak(&self, icon: &Pattern<C>) -> Option<Peak> {
        self.peak_in(icon, self.height)
    }

    // Flat crops have CC=0. Keep the distance at the first position for
    // diagnostics, just like minMaxLoc over a constant score map.
    pub fn scores(&self, icon: &Pattern<C>, rows: usize) -> (f64, f64) {
        if let Some(p) = self.peak_in(icon, rows) {
            return (p.cc, p.similarity);
        }
        if self.width < icon.width || rows.min(self.height) < icon.height {
            return (0., 0.);
        }
        let sum = self.rect(0, icon.width, icon.height * (self.width + 1));
        let dot = products(icon, &self.pixels, self.width * C, 1, Kernel::Scalar)[0];
        (0., similarity(sum, icon.sums[3], dot))
    }

    // Centering an n-pixel window gives n*sum(a*b)-sum(a)*sum(b)
    // per channel. Compare squared coefficients, then normalize only the
    // winning positive peaks. The scan is row major to preserve ties.
    fn peak_in(&self, icon: &Pattern<C>, rows: usize) -> Option<Peak> {
        let rows = rows.min(self.height);
        if self.width < icon.width || rows < icon.height {
            return None;
        }
        let kernel = simd();
        let w = icon.width;
        let h = icon.height;
        let n = (w * h) as u32;
        let stride = self.width + 1;
        let dy = h * stride;
        let tx = icon.sums.map(|v| i64::from(v) - 128 * i64::from(n));
        let mut best = None;
        let mut ratio = 0.;
        let cols = self.width - w + 1;
        for y in 0..=rows - h {
            for left in (0..cols).step_by(LANES) {
                let x = left.min(cols.saturating_sub(LANES));
                let batch = cols.min(LANES);
                let i = y * stride + x;
                // A constant patch has zero variance at every candidate.
                if energy(
                    self.rect(i, w + batch - 1, dy),
                    ((w + batch - 1) * h) as u32,
                ) == 0.
                {
                    continue;
                }
                let src = &self.pixels[(y * self.width + x) * C..];
                let products = products(icon, src, self.width * C, batch, kernel);
                for (offset, &product) in products[..batch].iter().enumerate() {
                    let sums = self.rect(i + offset, w, dy);
                    let [b, g, r, _] = sums.map(i64::from);
                    let cov =
                        (i64::from(product) * i64::from(n) - b * tx[0] - g * tx[1] - r * tx[2])
                            as f64;
                    if cov <= 0. {
                        continue;
                    }
                    let var = energy(sums, n);
                    if var > 0. && cov * cov / var > ratio {
                        ratio = cov * cov / var;
                        best = Some(Peak {
                            x: x + offset,
                            y,
                            cc: (ratio / icon.energy).sqrt(),
                            similarity: similarity(sums, icon.sums[3], product),
                        });
                    }
                }
            }
        }
        best
    }
}

fn similarity(sums: Moments, power: u32, dot: i32) -> f64 {
    let [b, g, r, sq] = sums.map(i64::from);
    let product = i64::from(dot) + 128 * (b + g + r);
    let err = sq + i64::from(power) - 2 * product;
    let norm = (sq as f64 * f64::from(power)).sqrt();
    (1. - err as f64 / norm).max(0.)
}

const LANES: usize = 8;

#[derive(Clone, Copy)]
enum Kernel {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "x86_64")]
    Vnni,
}

fn simd() -> Kernel {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx512vnni") && is_x86_feature_detected!("avx512bw") {
            return Kernel::Vnni;
        }
        if is_x86_feature_detected!("avx2") {
            return Kernel::Avx2;
        }
    }
    Kernel::Scalar
}

fn products<const C: usize>(
    icon: &Pattern<C>,
    src: &[u8],
    step: usize,
    batch: usize,
    kernel: Kernel,
) -> [i32; LANES] {
    let span = (C * icon.width).next_multiple_of(64);
    if batch == LANES {
        // SAFETY: simd() has checked the required CPU features. All
        // eight consecutive pixel positions fit in this row. The
        // zero-padded template never reads beyond span, and the image carries
        // a final 64-byte guard for the last unaligned load of the final row.
        assert!(src.len() >= (icon.height - 1) * step + span + (LANES - 1) * C);
        match kernel {
            #[cfg(target_arch = "x86_64")]
            Kernel::Vnni => return unsafe { vnni::<C>(&icon.pixels, src, span, step) },
            #[cfg(target_arch = "x86_64")]
            Kernel::Avx2 => return unsafe { avx2::<C>(&icon.pixels, src, span, icon.width, step) },
            Kernel::Scalar => {}
        }
    }
    let mut out = [0; LANES];
    for (k, sum) in out[..batch].iter_mut().enumerate() {
        for (j, row) in icon.pixels.chunks_exact(span).enumerate() {
            let pos = j * step + C * k;
            let patch = &src[pos..pos + icon.width * C];
            *sum += row
                .iter()
                .zip(patch)
                .map(|(&t, &p)| i32::from(t as i8) * i32::from(p))
                .sum::<i32>();
        }
    }
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512vnni,avx512bw")]
unsafe fn vnni<const C: usize>(tpl: &[u8], src: &[u8], span: usize, step: usize) -> [i32; LANES] {
    use std::arch::x86_64::*;
    let mut acc = [_mm512_setzero_si512(); LANES];
    for (i, row) in tpl.chunks_exact(span).enumerate() {
        for (k, t) in row.as_chunks::<64>().0.iter().enumerate() {
            // SAFETY: products verified all 64-byte loads fit. Inactive
            // columns in t are zero. At 64x64 the sum fits in i32.
            unsafe {
                let a = _mm512_loadu_si512(t.as_ptr().cast());
                for (j, value) in acc.iter_mut().enumerate() {
                    let p = src.as_ptr().add(i * step + k * 64 + j * C);
                    let b = _mm512_loadu_si512(p.cast());
                    *value = _mm512_dpbusd_epi32(*value, b, a);
                }
            }
        }
    }
    acc.map(|a| _mm512_reduce_add_epi32(a))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn avx2<const C: usize>(
    tpl: &[u8],
    src: &[u8],
    span: usize,
    width: usize,
    step: usize,
) -> [i32; LANES] {
    use std::arch::x86_64::*;
    let mut acc = [_mm256_setzero_si256(); LANES];
    for (i, row) in tpl.chunks_exact(span).enumerate() {
        for (k, t) in row.as_chunks::<16>().0[..(width * C).div_ceil(16)]
            .iter()
            .enumerate()
        {
            // SAFETY: as in vnni, but process sixteen bytes per load and
            // widen before multiplication so no pair can saturate.
            unsafe {
                let a = _mm256_cvtepi8_epi16(_mm_loadu_si128(t.as_ptr().cast()));
                for (j, value) in acc.iter_mut().enumerate() {
                    let p = src.as_ptr().add(i * step + k * 16 + j * C);
                    let b = _mm256_cvtepu8_epi16(_mm_loadu_si128(p.cast()));
                    *value = _mm256_add_epi32(*value, _mm256_madd_epi16(a, b));
                }
            }
        }
    }
    acc.map(|v| {
        let s = _mm_add_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
        let pairs = _mm_hadd_epi32(s, s);
        _mm_cvtsi128_si32(_mm_hadd_epi32(pairs, pairs))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_products_match_a_scalar_dot_at_the_last_row_and_column() {
        check::<1>();
        check::<3>();
    }

    fn check<const C: usize>() {
        let mut seed = 9u32;
        let mut pixels = |n| {
            (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect::<Vec<_>>()
        };
        for width in [1, 5, 8, 13, 16, 19, 21, 22, 27, 42, 43, 64] {
            let height = width.max(19);
            let step = (width + LANES - 1) * C;
            let template = pixels(C * width * height);
            let icon = Pattern::<C>::new(&template, width).unwrap();
            let frame = Surface::<C>::new(pixels(step * height), step / C).unwrap();
            let expected = products(&icon, &frame.pixels, step, LANES, Kernel::Scalar);
            assert_eq!(
                products(&icon, &frame.pixels, step, LANES, simd()),
                expected
            );
            #[cfg(target_arch = "x86_64")]
            if is_x86_feature_detected!("avx2") {
                assert_eq!(
                    products(&icon, &frame.pixels, step, LANES, Kernel::Avx2),
                    expected
                );
            }
        }
    }

    #[test]
    fn flat_background_is_not_a_match_and_equal_peaks_keep_the_first() {
        let mut pixels = vec![220; 320 * 310 * 3];
        let patch: Vec<_> = (0..15 * 16 * 3).map(|x| (x * 7 % 222) as u8).collect();
        let icon = Pattern::<3>::new(&patch, 15).unwrap();
        let blank = Surface::new(pixels.clone(), 320).unwrap();
        assert!(blank.peak(&icon).is_none());
        // The prefix sum of squares has wrapped by this row.
        for x in [13, 305] {
            for (dy, row) in patch.as_chunks::<45>().0.iter().enumerate() {
                let start = 3 * ((294 + dy) * 320 + x);
                pixels[start..start + 45].copy_from_slice(row);
            }
        }
        let hit = Surface::new(pixels, 320).unwrap().peak(&icon).unwrap();
        assert_eq!((hit.x, hit.y), (13, 294));
        assert!((hit.cc - 1.).abs() < 1e-10);
        assert_eq!(hit.similarity, 1.);
        let same = Surface::new(patch, 15).unwrap().peak(&icon).unwrap();
        assert_eq!((same.x, same.y), (0, 0));
    }
}
