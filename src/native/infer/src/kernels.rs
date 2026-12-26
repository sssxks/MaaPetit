mod conv;
mod float;
mod movement;

pub(crate) use conv::convolve;
pub(crate) use float::{binary, resize, softmax};
pub(crate) use movement::{concat, gather, pad, slice, transpose};

use crate::op::Quant;

pub(crate) fn quantize(x: &[f32], q: Quant, y: &mut [u8]) {
    for (x, y) in x.iter().zip(y) {
        *y = ((*x / q.scale).round_ties_even() + q.zero as f32) as u8;
    }
}

pub(crate) fn dequantize(x: &[u8], q: Quant, y: &mut [f32]) {
    for (&x, y) in x.iter().zip(y) {
        *y = (x as f32 - q.zero as f32) * q.scale;
    }
}

pub(crate) fn add(lhs: &[u8], rhs: &[u8], [a, b, c]: [Quant; 3], dst: &mut [u8]) {
    let ka = a.scale / c.scale;
    let kb = b.scale / c.scale;
    for ((&x, &y), out) in lhs.iter().zip(rhs).zip(dst) {
        let sum = (x as f32 - a.zero as f32) * ka + (y as f32 - b.zero as f32) * kb;
        *out = (sum.round_ties_even() + c.zero as f32) as u8;
    }
}

pub(crate) fn lookup(x: &[u8], table: &[u8], dst: &mut [u8]) {
    for (&v, out) in x.iter().zip(dst) {
        *out = table[v as usize];
    }
}

pub(crate) fn max_pool(src: &[u8], dims: &[usize], size: usize, dst: &mut [u8]) {
    let (h, w, c) = (dims[1], dims[2], dims[3]);
    let pad = size / 2;
    for (i, output) in dst.chunks_exact_mut(c).enumerate() {
        let (y, x) = (i / w, i % w);
        output.fill(0);
        for row in y.saturating_sub(pad)..(y + pad + 1).min(h) {
            for col in x.saturating_sub(pad)..(x + pad + 1).min(w) {
                let start = (row * w + col) * c;
                for (out, &v) in output.iter_mut().zip(&src[start..start + c]) {
                    *out = (*out).max(v);
                }
            }
        }
    }
}
