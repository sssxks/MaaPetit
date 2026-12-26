use crate::op::Binary;

pub(crate) fn softmax(x: &[f32], dims: &[usize], axis: usize, y: &mut [f32]) {
    let inner: usize = dims[axis + 1..].iter().product();
    let block = inner * dims[axis];
    for (src, dst) in x.chunks_exact(block).zip(y.chunks_exact_mut(block)) {
        for i in 0..inner {
            let mut max = f32::NEG_INFINITY;
            for j in (i..block).step_by(inner) {
                max = max.max(src[j]);
            }
            let mut sum = 0.;
            for j in (i..block).step_by(inner) {
                let v = (src[j] - max).exp();
                dst[j] = v;
                sum += v;
            }
            for j in (i..block).step_by(inner) {
                dst[j] /= sum;
            }
        }
    }
}

pub(crate) fn coordinate(i: usize, from: usize, to: usize) -> (usize, usize, f32) {
    let p = ((i as f32 + 0.5) / (to as f32 / from as f32) - 0.5).clamp(0., (from - 1) as f32);
    let a = p as usize;
    (a, (a + 1).min(from - 1), p - a as f32)
}

pub(crate) fn resize(x: &[f32], dims: &[usize], h: usize, w: usize, y: &mut [f32]) {
    let (from_h, from_w) = (dims[2], dims[3]);
    for (src, dst) in x
        .chunks_exact(from_h * from_w)
        .zip(y.chunks_exact_mut(h * w))
    {
        for (i, row) in dst.chunks_exact_mut(w).enumerate() {
            let (top, bottom, dy) = coordinate(i, from_h, h);
            for (j, v) in row.iter_mut().enumerate() {
                let (left, right, dx) = coordinate(j, from_w, w);
                *v = src[top * from_w + left] * ((1. - dy) * (1. - dx))
                    + src[top * from_w + right] * ((1. - dy) * dx)
                    + src[bottom * from_w + left] * (dy * (1. - dx))
                    + src[bottom * from_w + right] * (dy * dx);
            }
        }
    }
}

fn broadcast(mut i: usize, source: &[usize], target: &[usize]) -> usize {
    let (mut index, mut stride) = (0, 1);
    for (&n, &m) in source.iter().rev().zip(target.iter().rev()) {
        if n > 1 {
            index += i % m * stride;
        }
        stride *= n;
        i /= m;
    }
    index
}

pub(crate) fn binary(
    op: Binary,
    (x, xd): (&[f32], &[usize]),
    (y, yd): (&[f32], &[usize]),
    out: &mut [f32],
    dims: &[usize],
) {
    let index = |i: usize, d: &[usize]| if d == dims { i } else { broadcast(i, d, dims) };
    for (i, z) in out.iter_mut().enumerate() {
        let a = x[index(i, xd)];
        let b = y[index(i, yd)];
        *z = match op {
            Binary::Add => a + b,
            Binary::Sub => a - b,
            Binary::Mul => a * b,
            Binary::Div => a / b,
        };
    }
}

pub(crate) fn sample(
    x: &[f32],
    dims: &[usize],
    rows: &[crate::op::Linear],
    cols: &[crate::op::Linear],
    q: crate::op::Quant,
    out: &mut [u8],
) {
    let w = dims[3];
    let plane = dims[2] * w;
    for (row, dst) in rows.iter().zip(out.chunks_exact_mut(cols.len() * 3)) {
        let dy = row.mix;
        for (col, pixel) in cols.iter().zip(dst.as_chunks_mut::<3>().0) {
            let dx = col.mix;
            let a = (1. - dy) * (1. - dx);
            let b = (1. - dy) * dx;
            let c = dy * (1. - dx);
            let d = dy * dx;
            for (channel, v) in pixel.iter_mut().enumerate() {
                let top = channel * plane + row.lo * w;
                let bottom = channel * plane + row.hi * w;
                let value = x[top + col.lo] * a
                    + x[top + col.hi] * b
                    + x[bottom + col.lo] * c
                    + x[bottom + col.hi] * d;
                *v = ((value / q.scale).round_ties_even() + q.zero as f32) as u8;
            }
        }
    }
}
