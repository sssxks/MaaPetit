mod conv;
mod depthwise;
mod distribution;
pub(crate) use depthwise::depthwise;
mod float;
mod lookup;
mod movement;
mod upsample;
pub(crate) use upsample::upsample;

pub use conv::Cpu;
#[cfg(feature = "compiler")]
pub(crate) use float::coordinate;
pub(crate) use float::{binary, resize, sample, softmax};
pub(crate) use lookup::lookup;
pub(crate) use movement::{concat, gather, pad, slice, transpose};

use crate::op::Quant;

pub(crate) fn quantize(x: &[f32], q: Quant, y: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: detected AVX2 above. The same loop handles lane tails.
        unsafe {
            return quantize_avx2(x, q, y);
        }
    }
    quantize_slice(x, q, y)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn quantize_avx2(x: &[f32], q: Quant, y: &mut [u8]) {
    quantize_slice(x, q, y)
}

#[inline(always)]
fn quantize_slice(x: &[f32], q: Quant, y: &mut [u8]) {
    for (x, y) in x.iter().zip(y) {
        *y = ((*x / q.scale).round_ties_even() + q.zero as f32) as u8;
    }
}

pub(crate) fn dequantize(x: &[u8], q: Quant, y: &mut [f32]) {
    for (&x, y) in x.iter().zip(y) {
        *y = (x as f32 - q.zero as f32) * q.scale;
    }
}

pub(crate) fn add(lhs: &[u8], rhs: &[u8], q: [Quant; 3], dst: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: detected AVX2 above.
        unsafe {
            return add_avx2(lhs, rhs, q, dst);
        }
    }
    add_slice(lhs, rhs, q, dst)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn add_avx2(lhs: &[u8], rhs: &[u8], q: [Quant; 3], dst: &mut [u8]) {
    add_slice(lhs, rhs, q, dst)
}

#[inline(always)]
fn add_slice(lhs: &[u8], rhs: &[u8], [a, b, c]: [Quant; 3], dst: &mut [u8]) {
    let ka = a.scale / c.scale;
    let kb = b.scale / c.scale;
    for ((&x, &y), out) in lhs.iter().zip(rhs).zip(dst) {
        let sum = (x as f32 - a.zero as f32) * ka + (y as f32 - b.zero as f32) * kb;
        *out = (sum.round_ties_even() + c.zero as f32) as u8;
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
