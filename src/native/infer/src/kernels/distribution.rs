use crate::op::{Projection, Quant};
use crate::session::Inputs;

const fn triangle(m: usize) -> usize {
    m * (m + 1) / 2
}

// Use the same two rounded dequantizations as the unfused graph. Computing
// exp((x - max) * scale) would alter half-way cases at QuantizeLinear.
fn exponents(q: Quant) -> impl Iterator<Item = f32> {
    let value = move |x: u8| (x as f32 - q.zero as f32) * q.scale;
    (0..=255u8).flat_map(move |m| (0..=m).map(move |v| (value(v) - value(m)).exp()))
}

impl Projection {
    pub(crate) fn prepare(&mut self) {
        self.exp = Vec::with_capacity(self.levels.len() * triangle(256));
        for &level in &self.levels {
            self.exp.extend(exponents(level));
        }
    }

    #[inline(always)]
    fn project(&self, logits: &[u8; 16], table: &[f32]) -> u8 {
        let max = *logits.iter().max().unwrap() as usize;
        let row = &table[triangle(max)..];
        let e = logits.map(|v| row[v as usize]);
        let sum: f32 = e.iter().sum();
        let mut dot = self.bias;
        for (v, w) in e.into_iter().zip(self.kernel) {
            let q = ((v / sum / self.probability.scale).round_ties_even()
                + self.probability.zero as f32) as u8;
            dot += q as i32 * w as i32;
        }
        ((dot as f32 * self.scale).round_ties_even() + self.zero as f32) as u8
    }

    /// Sparse detections share one score check across all four sides. Use
    /// the same sigmoid and inclusive rejection as the dense postprocessor.
    pub(crate) fn selected(&self, x: &Inputs<'_>, scores: &[f32], min: f32, out: &mut [u8]) {
        let n = out.len() / 4;
        let mut location = 0;
        out.fill(0);
        for level in 0..x.len() {
            let table = &self.exp[level * triangle(256)..];
            for pixel in x.bytes(level).as_chunks::<64>().0 {
                if !scores
                    .chunks_exact(n)
                    .all(|row| super::sigmoid(row[location]) <= min)
                {
                    for (side, bins) in pixel.as_chunks::<16>().0.iter().enumerate() {
                        out[side * n + location] = self.project(bins, table);
                    }
                }
                location += 1;
            }
        }
    }

    // One work queue spans all sides and all levels, including the short tail.
    pub(crate) fn run(&self, x: &Inputs<'_>, n: usize, mut start: usize, mut out: &mut [u8]) {
        while !out.is_empty() {
            let side = start / n;
            let mut location = start % n;
            for level in 0..x.len() {
                let src = x.bytes(level).as_chunks::<64>().0;
                if location >= src.len() {
                    location -= src.len();
                    continue;
                }
                let take = (src.len() - location).min(out.len());
                let table = &self.exp[level * triangle(256)..];
                for (pixel, dst) in src[location..location + take].iter().zip(&mut out[..take]) {
                    *dst = self.project(&pixel.as_chunks::<16>().0[side], table);
                }
                out = &mut out[take..];
                start += take;
                location = 0;
                if out.is_empty() {
                    return;
                }
            }
        }
    }
}

#[test]
fn projection_preserves_thresholds_after_softmax_and_rounding() {
    let level = Quant {
        scale: 0.07891506,
        zero: 133,
    };
    let mut p = Projection {
        levels: vec![level],
        probability: Quant {
            scale: 1. / 256.,
            zero: 0,
        },
        kernel: std::array::from_fn(|i| (i * 8) as i8),
        bias: -1234,
        scale: 0.008,
        zero: 12,
        exp: Vec::new(),
    };
    p.prepare();
    for m in 0..=255u8 {
        let logits = std::array::from_fn(|i| m.saturating_sub(((i * 13) % 49) as u8));
        let mut values = [0.; 16];
        let mut soft = [0.; 16];
        let mut probabilities = [0; 16];
        super::dequantize(&logits, level, &mut values);
        super::softmax(&values, &[16], 0, &mut soft);
        super::quantize(&soft, p.probability, &mut probabilities);
        let expected = probabilities
            .iter()
            .zip(p.kernel)
            .fold(p.bias, |dot, (&v, w)| dot + v as i32 * w as i32);
        assert_eq!(
            p.project(&logits, &p.exp),
            ((expected as f32 * p.scale).round_ties_even() + p.zero as f32) as u8
        )
    }
}
