//! Tree models consume the same planar RGB input. Interpolate probabilities
//! before thresholding, so sub-pixel edges survive the 480x288 -> 720p resize.
use ort::{session::Session, value::TensorRef};
use std::{env, path::Path};
const N: usize = 480 * 288;
const AREA: usize = 1280 * 720;
pub(super) struct Model {
    session: Session,
    input: Vec<f32>,
    probs: Vec<f32>,
}
pub(super) struct Masks {
    pub line: Vec<u8>,
    pub soil: Vec<u8>,
    pub chop: Vec<u8>,
}

fn prepare(view: &[u8], out: &mut [f32]) {
    const X: [&[f32]; 3] = [
        &[0.375, 0.375, 0.25],
        &[0.125, 0.375, 0.375, 0.125],
        &[0.25, 0.375, 0.375],
    ];
    const Y: [[f32; 3]; 2] = [[0.4, 0.4, 0.2], [0.2, 0.4, 0.4]];
    let pixels = view.as_chunks::<3>().0;
    for y in 0..288 {
        for x in 0..480 {
            let mut sum = [0f32; 3];
            for (dy, wy) in Y[y % 2].into_iter().enumerate() {
                let row = (y * 5 / 2 + dy) * 1280 + x * 8 / 3;
                let mut horizontal = [0f32; 3];
                for (px, &wx) in pixels[row..].iter().zip(X[x % 3]) {
                    for c in 0..3 {
                        horizontal[c] += f32::from(px[2 - c]) * wx;
                    }
                }
                for c in 0..3 {
                    sum[c] += horizontal[c] * wy;
                }
            }
            for c in 0..3 {
                out[c * N + y * 480 + x] = sum[c].round_ties_even() * (1. / 255.);
            }
        }
    }
}
pub(super) fn hud(x: usize, y: usize) -> bool {
    y < 92 || (y < 270 && x < 384) || (y >= 615 && x < 225) || (y >= 520 && x >= 955)
}
fn sample(p: &[f32], x: usize, y: usize) -> f32 {
    let u = ((x as f32 + 0.5) * 0.375 - 0.5).clamp(0., 479.);
    let v = (((y as f64 + 0.5) * 0.4 - 0.5) as f32).clamp(0., 287.);
    let i = u as usize;
    let j = v as usize;
    let lerp =
        |j: usize| p[j * 480 + i] * (1. - u.fract()) + p[j * 480 + (i + 1).min(479)] * u.fract();
    lerp(j) * (1. - v.fract()) + lerp((j + 1).min(287)) * v.fract()
}

impl Model {
    pub(super) fn load(path: &Path) -> Option<Self> {
        let dir = env::var_os("MAAFW_BINARY_PATH")
            .filter(|d| !d.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| env::current_exe().ok().map(|p| p.with_file_name("maafw")))?;
        ort::init_from(dir.join("onnxruntime_maa.dll"))
            .ok()?
            .commit();
        let session = Session::builder()
            .ok()?
            .with_intra_threads(3)
            .ok()?
            .commit_from_file(path)
            .ok()?;
        Some(Self {
            session,
            input: vec![0.; 3 * N],
            probs: vec![0.; 5 * N],
        })
    }
    pub(super) fn infer<const C: usize>(&mut self, bgr: &[u8]) -> Option<&[f32]> {
        if bgr.len() != AREA * 3 {
            return None;
        }
        prepare(bgr, &mut self.input);
        let input = TensorRef::from_array_view(([1, 3, 288, 480], self.input.as_slice())).ok()?;
        let result = self.session.run(ort::inputs![input]).ok()?;
        let (shape, data) = result[0].try_extract_tensor::<f32>().ok()?;
        if shape[..] != [1, C as i64, 288, 480] {
            return None;
        }
        for i in 0..N {
            let values: [f32; C] = std::array::from_fn(|c| data[i + c * N]);
            let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let ex = values.map(|v| (v - max).exp());
            let sum = ex.iter().sum::<f32>();
            if !sum.is_finite() {
                return None;
            }
            for (c, n) in ex.into_iter().enumerate() {
                self.probs[i + c * N] = n / sum;
            }
        }
        Some(&self.probs[..C * N])
    }

    pub(super) fn backward(&mut self, bgr: &[u8]) -> Option<Masks> {
        let p = self.infer::<5>(bgr)?;
        let mut masks = Masks {
            line: vec![0; AREA],
            soil: vec![0; AREA],
            chop: vec![0; AREA],
        };
        for y in 450..720 {
            for x in 109..1171 {
                if hud(x, y) || (y < 582 && (550..730).contains(&x)) {
                    continue;
                }
                let i = y * 1280 + x;
                if y >= 500 {
                    if sample(&p[N..], x, y) >= 0.45 {
                        masks.line[i] = 255;
                        continue;
                    }
                    if sample(&p[3 * N..], x, y) >= 0.45 {
                        masks.soil[i] = 255;
                    }
                }
                if (134..1146).contains(&x) && sample(&p[4 * N..], x, y) >= 0.48 {
                    masks.chop[i] = 255;
                }
            }
        }
        Some(masks)
    }
    pub(super) fn tiles(&mut self, bgr: &[u8]) -> Option<Vec<u8>> {
        let p = &self.infer::<3>(bgr)?[N..];
        let mut out = vec![0; AREA];
        let mut seeds = Vec::new();
        for y in 92..720 {
            for x in 0..1280 {
                if hud(x, y)
                    || ((306..395).contains(&y) && (609..679).contains(&x))
                    || ((395..459).contains(&y) && (607..664).contains(&x))
                {
                    continue;
                }
                let i = y * 1280 + x;
                let value = sample(p, x, y);
                if value >= 0.50 {
                    out[i] = 255;
                    seeds.push(i)
                } else if value >= 0.25 {
                    out[i] = 1
                }
            }
        }
        while let Some(i) = seeds.pop() {
            let (x, y) = (i % 1280, i / 1280);
            for row in y - 1..=(y + 1).min(719) {
                for col in x.saturating_sub(1)..=(x + 1).min(1279) {
                    let k = row * 1280 + col;
                    if out[k] == 1 {
                        out[k] = 255;
                        seeds.push(k)
                    }
                }
            }
        }
        for v in &mut out {
            if *v == 1 {
                *v = 0
            }
        }
        Some(out)
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_models() {
    let path = env::var_os("TREE_ORACLE")
        .expect("set TREE_ORACLE to the blind JSON trace in the replay directory");
    let dir = Path::new(&path).parent().unwrap();
    let models = crate::test_support::resources().join("model/tree");
    let mut view = Model::load(&models.join("chop_viewgen_seg.onnx")).unwrap();
    let mut tile = Model::load(&models.join("chop_tile_seg.onnx")).unwrap();
    for i in [1, 2, 3, 4, 32] {
        let frame = std::fs::read(dir.join(format!("frame{i}.bgr"))).unwrap();
        let masks = view.backward(&frame).unwrap();
        let expected = std::fs::read(dir.join(format!("input{i}.bgr"))).unwrap();
        let diff = expected
            .iter()
            .enumerate()
            .filter(|&(j, &v)| (view.input[(2 - j % 3) * N + j / 3] * 255.).round() as u8 != v)
            .count();
        assert_eq!(diff, 0, "input {i}");
        for (name, m) in [
            ("line", masks.line),
            ("soil", masks.soil),
            ("chop", masks.chop),
            ("tile", tile.tiles(&frame).unwrap()),
        ] {
            let expected = std::fs::read(dir.join(format!("{name}{i}.mask"))).unwrap();
            let n = m.iter().zip(expected).filter(|(x, y)| **x != *y).count();
            assert_eq!(n, 0, "{name} {i}");
        }
    }
}
