use crate::op::Binary;

/// Batched attention products. A shared two-dimensional right operand is
/// also used by the unquantized calibration graph.
pub(crate) fn matmul(x: &[f32], dims: &[usize], weights: &[f32], n: usize, y: &mut [f32]) {
    let k = dims[dims.len() - 1];
    let m = dims[dims.len() - 2];
    for ((a, b), out) in x
        .chunks_exact(k * m)
        .zip(weights.chunks_exact(k * n).cycle())
        .zip(y.chunks_exact_mut(m * n))
    {
        #[cfg(feature = "compiler")]
        if n >= 120 {
            // SAFETY: checked row-major shapes give disjoint m*k, k*n and m*n slices.
            unsafe {
                matrixmultiply::sgemm(
                    m,
                    k,
                    n,
                    1.,
                    a.as_ptr(),
                    k as isize,
                    1,
                    b.as_ptr(),
                    n as isize,
                    1,
                    0.,
                    out.as_mut_ptr(),
                    n as isize,
                    1,
                );
            }
            continue;
        }
        for (src, dst) in a.chunks_exact(k).zip(out.chunks_exact_mut(n)) {
            dst.fill(0.);
            for (&v, row) in src.iter().zip(b.chunks_exact(n)) {
                for (t, &w) in dst.iter_mut().zip(row) {
                    *t += v * w;
                }
            }
        }
    }
}

#[test]
fn attention_heads_use_independent_matrices() {
    let x = [1., 2., 3., 4.];
    let mut out = [0.; 4];
    matmul(
        &x,
        &[1, 2, 1, 2],
        &[0., 1., 1., 0., 2., 0., 0., 3.],
        2,
        &mut out,
    );
    assert_eq!(out, [2., 1., 6., 12.]);
    matmul(&x, &[1, 2, 1, 2], &[1., 0., 1., 1.], 2, &mut out);
    assert_eq!(out, [3., 2., 7., 4.]);
}

pub(crate) fn layer_norm(x: &[f32], epsilon: f32, gain: &[f32], bias: &[f32], y: &mut [f32]) {
    let k = gain.len();
    for (src, dst) in x.chunks_exact(k).zip(y.chunks_exact_mut(k)) {
        let mean = src.iter().sum::<f32>() / k as f32;
        let mut sum = 0.;
        for (&a, v) in src.iter().zip(&mut *dst) {
            *v = a - mean;
            sum += *v * *v;
        }
        let std = (sum / k as f32 + epsilon).sqrt();
        for ((v, &scale), &offset) in dst.iter_mut().zip(gain).zip(bias) {
            *v = (*v / std) * scale + offset;
        }
    }
}

#[test]
fn layer_norm_centers_each_token_with_a_shared_affine_map() {
    let mut y = [0.; 4];
    layer_norm(&[2., 2., -1., 1.], 3., &[2., 4.], &[5., 6.], &mut y);
    assert_eq!(y, [5., 6., 4., 8.]);
}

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

// Rounding of the four products matters at half-integers before Quantize.
// Freeze the evaluation order chosen for the reference backend in the model.
#[inline]
fn interpolate([tl, tr, bl, br]: [f32; 4], [a, b, c, d]: [f32; 4], fused: bool) -> f32 {
    if fused {
        let top = tl.mul_add(a, tr * b);
        br.mul_add(d, bl.mul_add(c, top))
    } else {
        tl * a + tr * b + bl * c + br * d
    }
}

pub(crate) fn resize(
    x: &[f32],
    dims: &[usize],
    h: usize,
    w: usize,
    fused: bool,
    start: usize,
    y: &mut [f32],
) {
    let (from_h, from_w) = (dims[2], dims[3]);
    for (i, row) in y.chunks_exact_mut(w).enumerate() {
        let offset = (start + i) / h * from_h * from_w;
        let (top, bottom, dy) = coordinate((start + i) % h, from_h, h);
        let a = &x[offset + top * from_w..][..from_w];
        let b = &x[offset + bottom * from_w..][..from_w];
        let blend = |l: usize, r: usize, dx: f32| {
            interpolate(
                [a[l], a[r], b[l], b[r]],
                [
                    (1. - dy) * (1. - dx),
                    (1. - dy) * dx,
                    dy * (1. - dx),
                    dy * dx,
                ],
                fused,
            )
        };
        // Adjacent source pixels share four output points in a 4x decoder.
        // Handle clamped boundaries exactly as the general half-pixel rule.
        if w == 4 * from_w {
            let first = blend(0, 0, 0.);
            row[..2].fill(first);
            for (col, block) in row[2..w - 2].as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *block = [0.125, 0.375, 0.625, 0.875].map(|dx| blend(col, col + 1, dx));
            }
            row[w - 2..].fill(blend(from_w - 1, from_w - 1, 0.));
        } else {
            for (j, val) in row.iter_mut().enumerate() {
                let (l, r, dx) = coordinate(j, from_w, w);
                *val = blend(l, r, dx);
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

fn map_rows(x: &[f32], y: &[f32], out: &mut [f32], apply: impl Fn(f32, f32) -> f32) {
    if let [b] = y {
        for (v, &a) in out.iter_mut().zip(x) {
            *v = apply(a, *b);
        }
        return;
    }
    for (src, dst) in x.chunks_exact(y.len()).zip(out.chunks_exact_mut(y.len())) {
        for ((v, &a), &b) in dst.iter_mut().zip(src).zip(y) {
            *v = apply(a, b);
        }
    }
}

pub(crate) fn binary(
    op: Binary,
    (x, xd): (&[f32], &[usize]),
    (y, yd): (&[f32], &[usize]),
    out: &mut [f32],
    dims: &[usize],
) {
    // Dense rows, scalars, and trailing dimensions need no mixed-radix index.
    // Keep division out of the inner loop of the box decoder.
    let rows = |x: &[f32], y: &[f32], out: &mut [f32]| match op {
        Binary::Add => map_rows(x, y, out, |a, b| a + b),
        Binary::Sub => map_rows(x, y, out, |a, b| a - b),
        Binary::Mul => map_rows(x, y, out, |a, b| a * b),
        Binary::Div => map_rows(x, y, out, |a, b| a / b),
    };
    if xd == dims {
        let first = yd.iter().take_while(|&&d| d == 1).count();
        if dims.ends_with(&yd[first..]) {
            return rows(x, y, out);
        }
        if yd.last() == Some(&1)
            && let Some(&n) = dims.last()
        {
            for (i, (src, dst)) in x.chunks_exact(n).zip(out.chunks_exact_mut(n)).enumerate() {
                let j = broadcast(i * n, yd, dims);
                rows(src, &y[j..j + 1], dst);
            }
            return;
        }
    }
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
    fused: bool,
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
                let value = interpolate(
                    [
                        x[top + col.lo],
                        x[top + col.hi],
                        x[bottom + col.lo],
                        x[bottom + col.hi],
                    ],
                    [a, b, c, d],
                    fused,
                );
                *v = ((value / q.scale).round_ties_even() + q.zero as f32) as u8;
            }
        }
    }
}

#[test]
fn half_integer_resize_matches_both_reference_paths() {
    let values = [0x3d50d0d2, 0x3d30b0b1, 0x3d30b0b1, 0x3d109091].map(f32::from_bits);
    let weights = [0.125, 0.125, 0.375, 0.375];
    assert_eq!(interpolate(values, weights, false).to_bits(), 0x3d28a8aa);
    assert_eq!(interpolate(values, weights, true).to_bits(), 0x3d28a8a9);
}

#[test]
fn fourfold_resize_handles_chunks_crossing_channel_boundaries() {
    let x = [1., 3., 5., 7., 8., 6., 4., 2.];
    for fused in [true, false] {
        let mut rows = [0.; 128];
        for (j, part) in rows.chunks_mut(8 * 3).enumerate() {
            resize(&x, &[1, 2, 2, 2], 8, 8, fused, j * 3, part);
        }
        for (i, &value) in rows.iter().enumerate() {
            let offset = i / 64 * 4;
            let (top, bottom, dy) = coordinate(i / 8 % 8, 2, 8);
            let (left, right, dx) = coordinate(i % 8, 2, 8);
            let at = |y, x0| x[offset + y * 2 + x0];
            let expected = interpolate(
                [
                    at(top, left),
                    at(top, right),
                    at(bottom, left),
                    at(bottom, right),
                ],
                [
                    (1. - dy) * (1. - dx),
                    (1. - dy) * dx,
                    dy * (1. - dx),
                    dy * dx,
                ],
                fused,
            );
            assert_eq!(value, expected);
        }
    }
}
