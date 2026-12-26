use crate::session::Inputs;

pub(crate) fn transpose<T: Copy>(x: &[T], dims: &[usize], perm: &[usize], out: &mut [T]) {
    let mut strides = [1; 8];
    for i in (1..dims.len()).rev() {
        strides[i - 1] = strides[i] * dims[i];
    }
    for (i, v) in out.iter_mut().enumerate() {
        let (mut remaining, mut source) = (i, 0);
        for &axis in perm.iter().rev() {
            source += (remaining % dims[axis]) * strides[axis];
            remaining /= dims[axis];
        }
        *v = x[source];
    }
}

pub(crate) fn slice<T: Copy>(
    x: &[T],
    dims: &[usize],
    start: &[usize],
    to: &[usize],
    out: &mut [T],
) {
    let axis = (0..dims.len()).rfind(|&i| dims[i] != to[i]).unwrap_or(0);
    let inner: usize = to[axis..].iter().product();
    let mut base = 0;
    for (&n, &s) in dims.iter().zip(start) {
        base = base * n + s;
    }
    for (i, v) in out.chunks_exact_mut(inner).enumerate() {
        let mut stride = dims[axis..].iter().product::<usize>();
        let (mut r, mut pos) = (i, base);
        for d in (0..axis).rev() {
            pos += r % to[d] * stride;
            stride *= dims[d];
            r /= to[d];
        }
        v.copy_from_slice(&x[pos..pos + inner]);
    }
}

pub(crate) fn gather<T: Copy>(x: &[T], cols: usize, indices: &[usize], out: &mut [T]) {
    for (&row, dst) in indices.iter().zip(out.chunks_exact_mut(cols)) {
        dst.copy_from_slice(&x[row * cols..(row + 1) * cols]);
    }
}

pub(crate) fn pad<T: Copy + Default>(x: &[T], width: usize, n: usize, out: &mut [T]) {
    for (src, dst) in x.chunks_exact(width).zip(out.chunks_exact_mut(width + n)) {
        dst[..width].copy_from_slice(src);
        dst[width..].fill(T::default());
    }
}

pub(crate) fn concat(inputs: &Inputs<'_>, axis: usize, tables: &[Vec<u8>], out: &mut [u8]) {
    let rows: usize = inputs.dims(0)[..axis].iter().product();
    let stride = out.len() / rows;
    let mut start = 0;
    for i in 0..inputs.len() {
        let x = inputs.bytes(i);
        let n = x.len() / rows;
        let table = tables.get(i).filter(|v| !v.is_empty());
        for (src, dst) in x.chunks_exact(n).zip(out.chunks_exact_mut(stride)) {
            let y = &mut dst[start..start + n];
            if let Some(t) = table {
                super::lookup(src, t, y);
            } else {
                y.copy_from_slice(src);
            }
        }
        start += n;
    }
}
