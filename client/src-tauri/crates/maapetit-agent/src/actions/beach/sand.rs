use super::{
    super::cv::{Cv, AREA, NEAREST},
    lane::{ocean, valid},
    shore::components,
};

pub(super) const SIZE: usize = 320 * 192;
pub(super) fn grid(test: impl Fn(usize) -> bool) -> Vec<u8> {
    (0..SIZE).map(|i| u8::from(test(i))).collect()
}
pub(super) fn shrink(cv: &Cv, m: Option<&[u8]>) -> Vec<u8> {
    m.map_or_else(
        || vec![0; SIZE],
        |v| {
            if v.len() == SIZE {
                v.to_vec()
            } else {
                cv.resize(v, 1280, 1, (320, 192), NEAREST)
            }
        },
    )
}
pub(super) fn area(m: &[u8]) -> usize {
    m.iter().filter(|&&p| p != 0).count()
}
// Rectangular binary morphology with a neutral border. A summed-area
// table makes both opening and closing independent of the kernel size.
pub(super) fn square(mask: &[u8], radius: usize, erode: bool) -> Vec<u8> {
    let mut sat = vec![0u32; 321 * 193];
    for y in 0..192 {
        let mut row = 0;
        for x in 0..320 {
            row += u32::from((mask[y * 320 + x] == 0) == erode);
            sat[(y + 1) * 321 + x + 1] = sat[y * 321 + x + 1] + row;
        }
    }
    grid(|i| {
        let (x, y) = (i % 320, i / 320);
        let (l, r) = (x.saturating_sub(radius), (x + radius + 1).min(320));
        let (t, b) = (
            y.saturating_sub(radius) * 321,
            (y + radius + 1).min(192) * 321,
        );
        (sat[b + r] + sat[t + l] > sat[t + r] + sat[b + l]) != erode
    })
}
pub(super) fn opened(m: &[u8]) -> Vec<u8> {
    square(&square(m, 2, true), 2, false)
}
pub(super) fn border(m: &[u8], v: u8, min: usize) -> Vec<u8> {
    let mut out = vec![0; SIZE];
    components(opened(&grid(|i| m[i] == v && valid(i))), 320, |g| {
        if g.len() >= min
            && g.iter().any(|&i| {
                i % 320 <= 4 || i % 320 >= 315 || i / 320 <= 58 || v == 3 && i / 320 >= 181
            })
        {
            for &i in g {
                out[i] = 1
            }
        }
    });
    out
}
pub(super) fn connected(m: Vec<u8>, seed: &[u8]) -> Vec<u8> {
    let mut out = vec![0; SIZE];
    components(m, 320, |g| {
        if g.iter().any(|&i| seed[i] != 0) {
            for &i in g {
                out[i] = 1
            }
        }
    });
    out
}
pub(super) fn infer(m: &[u8], sea: &[u8], strict: bool) -> i8 {
    let sand = border(m, 3, 380);
    let deep = border(m, 1, 380);
    let mut s = [0i32; 2];
    let mut d = [0i32; 2];
    let mut shallow = [0i32; 2];
    for i in 0..SIZE {
        let j = usize::from(i % 320 >= 160);
        s[j] += i32::from(sand[i] != 0 && sea[i] == 0);
        d[j] += i32::from(deep[i] != 0 || sea[i] != 0);
        shallow[j] += i32::from(m[i] == 2 && valid(i) && sea[i] == 0)
    }
    let majority = |[a, b]: [i32; 2]| {
        if if strict {
            a.max(b) >= 650 && a.max(b) * 4 >= 7 * a.min(b).max(1)
        } else {
            a.max(b) >= 260 && (a - b).abs() >= 80
        } {
            (a - b).signum() as i8
        } else {
            0
        }
    };
    let sand = majority(s);
    let water = -majority(d);
    if !strict {
        return if sand != 0 { sand } else { water };
    }
    let other = usize::from(sand == 1);
    if sand == 0 || d[other] + shallow[other] < 450 {
        water
    } else if water != 0 && sand != water {
        0
    } else {
        sand
    }
}
pub(super) fn heal(cv: &Cv, m: &mut [u8], frame: &[u8], pier: Option<&[u8]>, deep: Option<&[u8]>) {
    let seed = grid(|i| i >= 54 * 320 && m[i] == 3);
    let n = area(&seed);
    if n < 600 {
        return;
    }
    let small = cv.resize(frame, 1280, 3, (320, 192), AREA);
    let lab = cv.lab(&small, 320);
    let mut hist = [[0usize; 256]; 3];
    for (p, &s) in lab.chunks_exact(3).zip(&seed) {
        if s != 0 {
            for j in 0..3 {
                hist[j][p[j] as usize] += 1
            }
        }
    }
    let med = hist.map(|a| {
        let nth = |k| {
            let mut sum = 0;
            a.iter()
                .position(|v| {
                    sum += v;
                    sum > k
                })
                .unwrap() as f64
        };
        (nth((n - 1) / 2) + nth(n / 2)) * 0.5
    });
    let pier = shrink(cv, pier);
    let sea = ocean(cv, m, deep);
    let candidate = grid(|i| {
        if i < 54 * 320
            || m[i] != 0
            || pier[i] != 0
            || sea[i] != 0
            || ((72..146).contains(&(i / 320)) && (138..182).contains(&(i % 320)))
        {
            return false;
        }
        let [b, g, r] = std::array::from_fn(|j| small[i * 3 + j] as i16);
        g - r < 10
            && b - r < 62
            && b.max(g).max(r) >= 72
            && b.min(g).min(r) < 205
            && (0..3).all(|j| (lab[i * 3 + j] as f64 - med[j]).abs() <= [52., 18., 32.][j])
    });
    if candidate.contains(&1) {
        let fill = connected(candidate, &square(&seed, 4, false));
        for (v, h) in m.iter_mut().zip(fill) {
            if h != 0 {
                *v = 3
            }
        }
    }
}
