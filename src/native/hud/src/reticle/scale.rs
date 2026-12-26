//! Keep the grey levels of desktop templates. OpenCV uses pixel-area
//! averages when shrinking and a cubic filter (a = -0.75) when enlarging.
const W: usize = 30;
const H: usize = 36;

fn overlap(i: usize, n: usize, out: usize) -> impl Iterator<Item = (usize, f32)> {
    let lo = i * n;
    let hi = lo + n;
    (lo / out..hi.div_ceil(out)).map(move |j| {
        let area = hi.min((j + 1) * out) - lo.max(j * out);
        (j, area as f32 / n as f32)
    })
}

fn cubic(i: usize, n: usize, out: usize) -> [(usize, f32); 4] {
    let pos = ((i as f64 + 0.5) * n as f64 / out as f64 - 0.5) as f32;
    let base = pos.floor();
    let x = pos - base;
    let inner = |t: f32| (1.25 * t - 2.25) * t * t + 1.;
    let a = -0.75 * (1. - x).powi(2) * x;
    let b = inner(x);
    let c = inner(1. - x);
    let weights = [a, b, c, 1. - a - b - c];
    std::array::from_fn(|j| {
        let index = (base as isize + j as isize - 1).clamp(0, n as isize - 1) as usize;
        (index, weights[j])
    })
}

pub(super) fn resize(src: &[u8; W * H], w: usize, h: usize) -> Vec<u8> {
    let mut dst = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let value = if w <= W && h <= H {
                let mut sum = 0.;
                for (j, wy) in overlap(y, H, h) {
                    let mut row = 0.;
                    for (i, wx) in overlap(x, W, w) {
                        row += f32::from(src[j * W + i]) * wx;
                    }
                    sum += row * wy;
                }
                sum.round_ties_even() as u8
            } else {
                let mut sum = 0.;
                for (j, wy) in cubic(y, H, h) {
                    for (i, wx) in cubic(x, W, w) {
                        sum += f32::from(src[j * W + i]) * wx * wy;
                    }
                }
                sum.round_ties_even() as u8
            };
            dst.push(value);
        }
    }
    dst
}

#[test]
fn desktop_template_interpolation_preserves_contrast_at_the_border() {
    let raw = std::array::from_fn(|i| {
        let (x, y) = (i % W, i / W);
        (71 * x + 23 * y + 2 * x * y) as u8
    });
    // First ten samples of the Python detector's reference templates.
    for (w, h, samples) in [
        (24, 29, [19, 104, 190, 71, 120, 185, 118, 121, 169, 50]),
        (32, 39, [0, 61, 127, 219, 70, 56, 138, 236, 159, 57]),
        (35, 42, [0, 49, 113, 200, 152, 20, 105, 161, 255, 119]),
    ] {
        assert_eq!(&resize(&raw, w, h)[..10], &samples);
    }
}
