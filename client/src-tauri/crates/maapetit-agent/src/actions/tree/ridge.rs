//! Refine four-class line predictions in the 480x270 road corridor.
use super::{super::template::hsv, axe::ellipse, mask, model::Model};
const W: usize = 480;
const H: usize = 270;
const SIZE: usize = W * H;

pub(super) fn lab([b, g, r]: [u8; 3]) -> [u8; 3] {
    // OpenCV's 8-bit path quantizes linear RGB to 0..2040 before XYZ.
    // The cube root is truncated to a single-precision mantissa before
    // rounding the transfer function to Q15. One Lab unit can flip a gate.
    static TABLES: std::sync::OnceLock<([i32; 256], [i32; 2041])> = std::sync::OnceLock::new();
    let (linear, curve) = TABLES.get_or_init(|| {
        let linear = std::array::from_fn(|n| {
            let x = n as f64 / 255.;
            let value = if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            };
            (2040. * value).round_ties_even() as i32
        });
        let curve = std::array::from_fn(|n| {
            let x = n as f32 * (1. / 2040.);
            let value = if x > 216. / 24389. {
                let root = f64::from(x).cbrt();
                let rounded = root as f32;
                if f64::from(rounded) > root {
                    rounded.next_down()
                } else {
                    rounded
                }
            } else {
                x.mul_add(841. / 108., 16. / 116.)
            };
            (32768. * value).round_ties_even() as i32
        });
        (linear, curve)
    });
    let [b, g, r] = [b, g, r].map(|v| linear[v as usize]);
    let xyz = |cr: i32, cg: i32, cb: i32| curve[((r * cr + g * cg + b * cb + 2048) >> 12) as usize];
    let x = xyz(1777, 1541, 778);
    let y = xyz(871, 2929, 296);
    let z = xyz(73, 448, 3575);
    [
        296 * y - (16 * 255 * 32768 + 50) / 100,
        500 * (x - y) + (128 << 15),
        200 * (y - z) + (128 << 15),
    ]
    .map(|v| ((v + 16384) >> 15).clamp(0, 255) as u8)
}
fn color(bgr: &[[u8; 3]], x: usize, y: usize) -> [u8; 3] {
    const WEIGHTS: [&[u16]; 3] = [&[3, 3, 2], &[1, 3, 3, 1], &[2, 3, 3]];
    let mut sums = [0; 3];
    for (j, &v) in WEIGHTS[y % 3].iter().enumerate() {
        let i = (y * 8 / 3 + j) * 1280 + x * 8 / 3;
        for (&p, &u) in bgr[i..].iter().zip(WEIGHTS[x % 3]) {
            for c in 0..3 {
                sums[c] += u16::from(p[c]) * u * v;
            }
        }
    }
    sums.map(|n| (n as f64 / 64.).round_ties_even() as u8)
}
fn resize(src: &[u8]) -> Vec<u8> {
    let h = src.len() / W;
    let mut out = vec![0; 1280 * 720];
    for (y, row) in src.chunks_exact(W).enumerate() {
        let start = (y * 720).div_ceil(h) * 1280;
        let end = ((y + 1) * 720).div_ceil(h) * 1280;
        let (first, rest) = out[start..end].split_at_mut(1280);
        for (dst, &[a, b, c]) in first
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(row.as_chunks::<3>().0)
        {
            *dst = [a, a, a, b, b, b, c, c];
        }
        for other in rest.chunks_exact_mut(1280) {
            other.copy_from_slice(first);
        }
    }
    out
}
fn compact(src: &[u8]) -> Vec<u8> {
    (0..SIZE)
        .map(|i| src[(i / W * 8 / 3) * 1280 + i % W * 8 / 3])
        .collect()
}
fn land(x: usize, y: usize) -> bool {
    !(y < 32 && x >= 268
        || y < 37 && x < 76
        || (32..91).contains(&y) && x < 115
        || y >= 226 && x < 76
        || y >= 199 && x >= 412
        || y >= 253 && x >= 393
        || (115..148).contains(&y) && (228..255).contains(&x)
        || (148..172).contains(&y) && (228..249).contains(&x))
}
fn open(m: &[u8]) -> Vec<u8> {
    ellipse(&ellipse(m, W, 1, false), W, 1, true)
}
fn close(m: &[u8], r: usize) -> Vec<u8> {
    ellipse(&ellipse(m, W, r, true), W, r, false)
}

fn guided(bgr: &[u8], water: &[u8], line: &[u8], soil: &[u8], gate: bool) -> Option<Vec<u8>> {
    let water = ellipse(&compact(water), W, 4, true);
    let mut soil = compact(soil);
    let mut seed = compact(line);
    let mut values = vec![0; SIZE];
    let mut sat = vec![0; SIZE];
    let mut road = Vec::new();
    let p = bgr.as_chunks::<3>().0;
    for i in 0..SIZE {
        let (x, y) = (i % W, i / W);
        if water[i] != 0 || !land(x, y) {
            soil[i] = 0;
            seed[i] = 0
        }
        let [b, g, r] = color(p, x, y);
        values[i] = lab([b, g, r])[0];
        sat[i] = hsv(r.into(), g.into(), b.into())[1];
        if soil[i] != 0 {
            seed[i] = 255;
            road.push(values[i]);
        }
    }
    if road.len() < 260 {
        return None;
    }
    road.sort_unstable();
    let pos = (road.len() - 1) as f64 * 0.45;
    let floor = (road[pos.floor() as usize] as f64 * (1. - pos.fract())
        + road[pos.ceil() as usize] as f64 * pos.fract()
        + 24.)
        .max(80.);
    let mut base = values.clone();
    let mut tmp = vec![0; SIZE];
    for dilate in [false, true] {
        mask::rect::<W>(&mut base, &mut tmp, 9, 9, dilate);
    }
    let mut corridor = close(&seed, 11);
    for i in 0..SIZE {
        if water[i] != 0
            || !land(i % W, i / W)
            || values[i].saturating_sub(base[i]) < 22
            || f64::from(values[i]) < floor
            || sat[i] > 134
        {
            corridor[i] = 0;
        }
    }
    let mut thin = close(&open(&corridor), 1);
    // Distance-transform threshold 6.5, using OpenCV's 5x5 chamfer weights.
    let mut fat = vec![0; SIZE];
    for i in 0..SIZE {
        if thin[i] == 0 {
            continue;
        }
        let (x, y) = (i % W, i / W);
        if (y.saturating_sub(6)..=(y + 6).min(H - 1)).all(|row| {
            let dx = [6, 6, 6, 5, 5, 4, 2][y.abs_diff(row)];
            !thin[row * W + x.saturating_sub(dx)..=row * W + (x + dx).min(W - 1)].contains(&0)
        }) {
            fat[i] = 255;
        }
    }
    if fat.contains(&255) {
        let reject = ellipse(&fat, W, 6, true);
        for (v, b) in thin.iter_mut().zip(reject) {
            *v &= !b;
        }
    }
    let mut out = vec![0; SIZE];
    mask::regions::<W, H>(thin, |r, pixels| {
        if r.area < 42 || r.w.max(r.h) < 15 || r.w.min(r.h) > 14 && r.area * 100 > 68 * r.w * r.h {
            return;
        }
        let mut component = vec![0; SIZE];
        for &i in pixels {
            component[i] = 255;
        }
        let mut n = 0;
        let mut covered = 0;
        for (i, v) in ellipse(&component, W, 7, true).into_iter().enumerate() {
            if v > 0 && component[i] == 0 {
                n += 1;
                covered += i32::from(soil[i] != 0);
            }
        }
        if covered * 10 >= n * 3 {
            for &i in pixels {
                out[i] = 255;
            }
        }
    });
    if !out.contains(&255) {
        return None;
    }
    if gate {
        let halo = ellipse(&compact(line), W, 16, true);
        let mut kept = vec![0; SIZE];
        mask::regions::<W, H>(compact(&resize(&out)), |_, pts| {
            if pts.iter().any(|&i| halo[i] != 0) {
                for &i in pts {
                    kept[i] = 255;
                }
            }
        });
        out = kept;
    }
    out.contains(&255).then(|| resize(&out))
}

impl Model {
    pub(super) fn white(&mut self, bgr: &[u8]) -> Option<Vec<u8>> {
        let p = self.infer::<4>(bgr)?;
        let plane = |c: usize, t: f32| {
            p[c * 480 * 288..(c + 1) * 480 * 288]
                .iter()
                .map(|&v| u8::from(v >= t) * 255)
                .collect::<Vec<_>>()
        };
        let mut line = resize(&plane(1, 0.42));
        let water = resize(&open(&plane(2, 0.50)));
        let mut soil = resize(&open(&plane(3, 0.45)));
        let mut n = 0;
        for (s, &w) in soil.iter_mut().zip(&water) {
            *s &= !w;
            n += usize::from(*s > 0);
        }
        let gate = line.iter().filter(|&&v| v != 0).count() >= 200;
        if n >= if gate { 1200 } else { 3500 } {
            if let Some(extra) = guided(bgr, &water, &line, &soil, gate) {
                for i in 0..line.len() {
                    line[i] = (line[i] | extra[i]) & !water[i];
                }
            }
        }
        Some(line)
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_ridge() {
    let path = std::env::var_os("TREE_ORACLE")
        .expect("set TREE_ORACLE to the blind JSON trace in the replay directory");
    let dir = std::path::Path::new(&path).parent().unwrap();
    let root = crate::test_support::resources().join("model");
    let mut line = Model::load(&root.join("inland/inland_seg.onnx")).unwrap();
    let mut tile = Model::load(&root.join("tree/chop_tile_seg.onnx")).unwrap();
    let mut differences = 0;
    for i in 0..18 {
        let path = if i < 4 {
            format!("frame{}.bgr", i + 1)
        } else {
            format!("road{i}.bgr")
        };
        let frame = std::fs::read(dir.join(path)).unwrap();
        for (name, m) in [
            ("ai", line.white(&frame).unwrap()),
            ("sand", tile.tiles(&frame).unwrap()),
        ] {
            let want = std::fs::read(dir.join(format!("{name}{i}.mask"))).unwrap();
            let diff = m.iter().zip(want).filter(|(a, b)| **a != *b).count();
            if diff > 0 {
                eprintln!("{name}{i}: {diff}");
                differences += diff;
            }
        }
    }
    assert_eq!(differences, 0)
}

#[cfg(test)]
#[test]
#[ignore = "requires an OpenCV BGR to Lab table (all 24-bit colors, blue changing fastest) beside TREE_ORACLE"]
fn compare_lab() {
    let path = std::env::var_os("TREE_ORACLE").unwrap();
    let bytes = std::fs::read(std::path::Path::new(&path).with_file_name("lab.bin")).unwrap();
    assert_eq!(bytes.len(), 3 << 24);
    let mut mismatches = 0;
    for (i, p) in bytes.chunks_exact(3).enumerate() {
        if lab([i as u8, (i >> 8) as u8, (i >> 16) as u8]) != p {
            mismatches += 1;
        }
    }
    assert_eq!(mismatches, 0);
}
