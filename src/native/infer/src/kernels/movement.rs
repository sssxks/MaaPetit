use crate::session::Inputs;

pub(crate) fn transpose<T: Copy>(x: &[T], dims: &[usize], perm: &[usize], out: &mut [T]) {
    // Collapse adjacent unchanged dimensions into matrix axes. This
    // avoids doing a division per dimension for every byte of a feature map.
    let matrix = match (dims, perm) {
        ([n, c, h, w], [0, 2, 3, 1]) => Some((*n, *c, h * w)),
        ([n, h, w, c], [0, 3, 1, 2]) => Some((*n, h * w, *c)),
        ([a, b, c, d], [0, 1, 3, 2]) => Some((a * b, *c, *d)),
        ([h, w, c], [2, 0, 1]) => Some((1, h * w, *c)),
        _ => None,
    };
    if let Some((_, rows, cols)) = matrix {
        let size = rows * cols;
        for (src, dst) in x.chunks_exact(size).zip(out.chunks_exact_mut(size)) {
            transpose_matrix(src, rows, cols, dst);
        }
        return;
    }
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
    let row = dims[axis..].iter().product::<usize>();
    // A channel split is the same contiguous interval in every pixel.
    // Unchanged axes have zero start, guaranteed by shape validation.
    if dims[..axis] == to[..axis] {
        for (src, dst) in x.chunks_exact(row).zip(out.chunks_exact_mut(inner)) {
            dst.copy_from_slice(&src[base..base + inner]);
        }
        return;
    }
    for (i, v) in out.chunks_exact_mut(inner).enumerate() {
        let mut stride = row;
        let (mut r, mut pos) = (i, base);
        for d in (0..axis).rev() {
            pos += r % to[d] * stride;
            stride *= dims[d];
            r /= to[d];
        }
        v.copy_from_slice(&x[pos..pos + inner]);
    }
}

#[test]
fn channel_split_and_spatial_crop_read_the_same_nhwc_offsets() {
    let src: Vec<u8> = (0..96).collect();
    let dims = [2, 3, 4, 4];
    for (start, to) in [
        ([0, 0, 0, 2], [2, 3, 4, 2]),
        ([0, 1, 0, 0], [2, 2, 4, 4]),
        ([0, 1, 1, 2], [2, 2, 2, 2]),
        ([1, 0, 0, 0], [1, 3, 4, 4]),
        ([0; 4], dims),
    ] {
        let mut output = vec![0; to.iter().product()];
        slice(&src, &dims, &start, &to, &mut output);
        let expected: Vec<_> = src
            .iter()
            .copied()
            .filter(|&i| {
                let i = i as usize;
                let point = [i / 48, i / 16 % 3, i / 4 % 4, i % 4];
                (0..4).all(|d| (start[d]..start[d] + to[d]).contains(&point[d]))
            })
            .collect();
        assert_eq!(output, expected);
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

pub(crate) fn concat(
    inputs: &Inputs<'_>,
    tables: &[Vec<u8>],
    rows: usize,
    stride: usize,
    first: usize,
    out: &mut [u8],
) {
    let mut start = 0;
    for i in 0..inputs.len() {
        let x = inputs.bytes(i);
        let n = x.len() / rows;
        let table = tables.get(i).filter(|v| !v.is_empty());
        for (src, dst) in x[first * n..]
            .chunks_exact(n)
            .zip(out.chunks_exact_mut(stride))
        {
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

fn transpose_matrix<T: Copy>(src: &[T], rows: usize, cols: usize, dst: &mut [T]) {
    if rows == 1 || cols == 1 {
        dst.copy_from_slice(src);
    } else if rows == 3 {
        let (a, bc) = src.split_at(cols);
        let (b, c) = bc.split_at(cols);
        for (pixel, ((&r, &g), &b)) in dst
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(a.iter().zip(b).zip(c))
        {
            *pixel = [r, g, b];
        }
    } else if cols == 2 {
        let (a, b) = dst.split_at_mut(rows);
        for (&[u, v], (x, y)) in src.as_chunks::<2>().0.iter().zip(a.iter_mut().zip(b)) {
            *x = u;
            *y = v;
        }
    } else {
        let mut start = 0;
        while start + 8 <= rows {
            let s = &src[start * cols..(start + 8) * cols];
            for (x, row) in dst.chunks_exact_mut(rows).enumerate() {
                let tile = &mut row[start..start + 8];
                for (k, v) in tile.iter_mut().enumerate() {
                    *v = s[k * cols + x];
                }
            }
            start += 8;
        }
        for (i, line) in src[start * cols..].chunks_exact(cols).enumerate() {
            for (&value, row) in line.iter().zip(dst.chunks_exact_mut(rows)) {
                row[start + i] = value;
            }
        }
    }
}
