pub(super) const W: usize = 1280;
pub(super) const H: usize = 720;
pub(super) const SIZE: usize = W * H;

pub(super) fn player(x: usize, y: usize) -> bool {
    ((306..395).contains(&y) && (609..679).contains(&x))
        || ((395..459).contains(&y) && (607..664).contains(&x))
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Region {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub cx: f64,
    pub cy: f64,
    pub area: usize,
}

/// Consume an 8-connected mask. The pixel list stays valid through the visitor.
pub(super) fn components(mask: Vec<u8>, visit: impl FnMut(Region, &[usize])) {
    regions::<W, H>(mask, visit)
}
pub(super) fn regions<const W: usize, const H: usize>(
    mut mask: Vec<u8>,
    mut visit: impl FnMut(Region, &[usize]),
) {
    let mut pixels = Vec::new();
    for i in 0..mask.len() {
        if mask[i] == 0 {
            continue;
        }
        pixels.clear();
        mask[i] = 0;
        pixels.push(i);
        let (mut x, mut y, mut right, mut bottom) = (W, H, 0, 0);
        let (mut sx, mut sy) = (0usize, 0usize);
        let mut k = 0;
        while k < pixels.len() {
            let p = pixels[k];
            k += 1;
            let (col, row) = (p % W, p / W);
            sx += col;
            sy += row;
            x = x.min(col);
            y = y.min(row);
            right = right.max(col);
            bottom = bottom.max(row);
            for r in row.saturating_sub(1)..=(row + 1).min(H - 1) {
                for c in col.saturating_sub(1)..=(col + 1).min(W - 1) {
                    let j = r * W + c;
                    if mask[j] != 0 {
                        pixels.push(j);
                        mask[j] = 0;
                    }
                }
            }
        }
        let area = pixels.len();
        visit(
            Region {
                x,
                y,
                w: right - x + 1,
                h: bottom - y + 1,
                cx: sx as f64 / area as f64,
                cy: sy as f64 / area as f64,
                area,
            },
            &pixels,
        );
    }
}

pub(super) fn filter(mask: Vec<u8>, mut keep: impl FnMut(Region) -> bool) -> Vec<u8> {
    let mut out = vec![0; SIZE];
    components(mask, |r, pixels| {
        if keep(r) {
            for &i in pixels {
                out[i] = 255
            }
        }
    });
    out
}

// Each doubling extends a flat min/max filter using the previous two endpoints.
// Filtering a 41x41 window takes four passes per axis, with neutral image borders.
pub(super) fn morph(data: &mut [u8], scratch: &mut [u8], rx: usize, ry: usize, dilate: bool) {
    rect::<W>(data, scratch, rx, ry, dilate)
}
pub(super) fn rect<const W: usize>(
    data: &mut [u8],
    scratch: &mut [u8],
    rx: usize,
    ry: usize,
    dilate: bool,
) {
    // Symmetric dilation/erosion needs the centre too. Start with radius one,
    // then combine overlapping windows at offsets of at most twice the radius.
    let mut flip = false;
    for (r, step) in [(rx, 1), (ry, W)] {
        let mut radius = 0usize;
        while radius < r {
            let d = (r - radius).min(2 * radius + 1);
            let (src, dst) = if flip {
                (&*scratch, &mut *data)
            } else {
                (&*data, &mut *scratch)
            };
            let combine = |x: u8, y: u8| if dilate { x.max(y) } else { x.min(y) };
            let len = if step == 1 { W } else { src.len() };
            let shift = d * step;
            for (a, b) in src.chunks_exact(len).zip(dst.chunks_exact_mut(len)) {
                for i in 0..shift {
                    b[i] = combine(a[i % step], combine(a[i], a[i + shift]));
                }
                for i in len - shift..len {
                    b[i] = combine(a[len - step + i % step], combine(a[i], a[i - shift]));
                }
                for (i, v) in b[shift..len - shift].iter_mut().enumerate() {
                    let edges = combine(a[i], a[i + 2 * shift]);
                    *v = if radius == 0 || d > radius {
                        combine(edges, a[i + shift])
                    } else {
                        edges
                    };
                }
            }
            flip = !flip;
            radius += d;
        }
    }
    if flip {
        data.copy_from_slice(scratch)
    }
}
