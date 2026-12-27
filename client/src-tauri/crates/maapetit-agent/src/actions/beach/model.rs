use super::super::cv::{Cv, AREA, LINEAR, NEAREST};
use super::{Detection, Point};
use ort::{session::Session, value::TensorRef};
use std::path::Path;

pub(super) struct Model {
    session: Session,
    input: Vec<f32>,
    width: usize,
    height: usize,
}
struct Letterbox {
    scale: f32,
    pad: [usize; 2],
    size: [usize; 2],
    origin: [usize; 2],
}

impl Letterbox {
    fn decode(&self, shape: &[i64], data: &[f32], confidence: f64) -> Option<Vec<Detection>> {
        let (n, stride, step) = match *shape {
            [1, 19, n] | [19, n] => (n as usize, 1, n as usize),
            [1, n, 19] | [n, 19] => (n as usize, 19, 1),
            _ => return None,
        };
        let mut hits = Vec::new();
        for i in 0..n {
            let get = |c: usize| data[i * stride + c * step];
            let mut id = 0;
            let mut score = get(4);
            for c in 1..15 {
                let v = get(4 + c);
                if v > score || v.is_nan() {
                    id = c;
                    score = v;
                }
            }
            if !(confidence as f32..=1.).contains(&score) || score <= 0. {
                continue;
            }
            let [x, y, w, h] = std::array::from_fn(get);
            if ![x, y, w, h].into_iter().all(f32::is_finite) {
                continue;
            }
            let map = |v: f32, k: usize| {
                ((v - self.pad[k] as f32) / self.scale).clamp(0., self.size[k] as f32) as f64
                    + self.origin[k] as f64
            };
            let rect = [
                map(x - w / 2., 0),
                map(y - h / 2., 1),
                map(x + w / 2., 0),
                map(y + h / 2., 1),
            ];
            if rect[2] > rect[0] && rect[3] > rect[1] {
                hits.push(Detection {
                    id: id as u8,
                    score: score.into(),
                    rect,
                    warning: None,
                });
            }
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut kept = 0;
        for i in 0..hits.len() {
            let hit = hits[i];
            if !hits[..kept]
                .iter()
                .any(|d| hit.id == d.id && hit.iou(*d) as f32 > 0.45)
            {
                hits[kept] = hit;
                kept += 1;
            }
        }
        hits.truncate(kept);
        Some(hits)
    }
}
impl Model {
    pub fn load(path: &Path, threads: usize) -> Option<Self> {
        let session = Session::builder()
            .ok()?
            .with_intra_op_spinning(false)
            .ok()?
            .with_inter_op_spinning(false)
            .ok()?
            .with_intra_threads(threads)
            .ok()?
            .commit_from_file(path)
            .ok()?;
        let [1, 3, h, w] = session.inputs().first()?.dtype().tensor_shape()?[..] else {
            return None;
        };
        if !(128..=1920).contains(&w) || !(128..=1920).contains(&h) {
            return None;
        }
        Some(Self {
            session,
            input: vec![0.; (3 * w * h) as usize],
            width: w as usize,
            height: h as usize,
        })
    }
    fn infer<T>(&mut self, decode: impl FnOnce(&[i64], &[f32]) -> Option<T>) -> Option<T> {
        let input =
            TensorRef::from_array_view(([1, 3, self.height, self.width], self.input.as_slice()))
                .ok()?;
        let result = self.session.run(ort::inputs![input]).ok()?;
        let (shape, data) = result[0].try_extract_tensor::<f32>().ok()?;
        decode(shape, data)
    }
    fn prepare(&mut self, bgr: &[u8], w: usize, [px, py]: [usize; 2]) {
        let plane = self.width * self.height;
        for (c, dst) in self.input.chunks_exact_mut(plane).enumerate() {
            for (row, src) in dst
                .chunks_exact_mut(self.width)
                .skip(py)
                .zip(bgr.chunks_exact(w * 3))
            {
                for (v, p) in row[px..px + w].iter_mut().zip(src.chunks_exact(3)) {
                    *v = f32::from(p[2 - c]) / 255.;
                }
            }
        }
    }
    pub fn detect(
        &mut self,
        cv: &Cv,
        bgr: &[u8],
        focus: Option<Point>,
        confidence: f64,
    ) -> Option<Vec<Detection>> {
        if bgr.len() != 1280 * 720 * 3 {
            return None;
        }
        let mut crop = Vec::new();
        let (src, size, origin) = if let Some((x, y)) = focus {
            let left = ((x - 256.).round_ties_even() as usize).min(768);
            let top = ((y - 256.).round_ties_even() as usize).min(208);
            crop.reserve_exact(512 * 512 * 3);
            for row in bgr.chunks_exact(3840).skip(top).take(512) {
                crop.extend_from_slice(&row[3 * left..][..1536]);
            }
            (crop.as_slice(), [512, 512], [left, top])
        } else {
            (bgr, [1280, 720], [0, 0])
        };
        let scale = (self.width as f64 / size[0] as f64).min(self.height as f64 / size[1] as f64);
        let [w, h] = size.map(|v| (v as f64 * scale).round_ties_even() as usize);
        let pad = [(self.width - w) / 2, (self.height - h) / 2];
        if w != self.width || h != self.height {
            self.input.fill(114. / 255.);
        }
        self.prepare(&cv.resize(src, size[0], 3, (w, h), LINEAR), w, pad);
        let transform = Letterbox {
            scale: scale as f32,
            pad,
            size,
            origin,
        };
        self.infer(|s, d| transform.decode(s, d, confidence))
    }

    pub fn segment(&mut self, cv: &Cv, bgr: &[u8], coastal: bool) -> Option<Vec<u8>> {
        if bgr.len() != 1280 * 720 * 3 || (self.width, self.height) != (320, 192) {
            return None;
        }
        self.prepare(&cv.resize(bgr, 1280, 3, (320, 192), AREA), 320, [0, 0]);
        const N: usize = 320 * 192;
        self.infer(|shape, data| {
            let c = if coastal { 3 } else { 4 };
            if shape != [1, c, 192, 320] && shape != [c, 192, 320] {
                return None;
            }
            let mut mask = vec![0; N];
            for (i, label) in mask.iter_mut().enumerate() {
                let mut best = data[i];
                for k in 1..c as usize {
                    if data[k * N + i] > best {
                        best = data[k * N + i];
                        *label = k as u8;
                    }
                }
                if coastal && *label != 0 {
                    let sum = (0..3).map(|k| (data[k * N + i] - best).exp()).sum::<f32>();
                    if 1. / sum < 0.5 {
                        *label = 0;
                    }
                }
            }
            Some(mask)
        })
    }
}

// Opening with a 3x3 ellipse. OpenCV ignores missing neighbours on the border.
pub(super) fn expand(cv: &Cv, labels: &[u8], class: u8) -> Vec<u8> {
    let mut out = vec![0; 320 * 192];
    for (i, &label) in labels.iter().enumerate() {
        if label != class {
            continue;
        }
        let (x, y) = (i % 320, i / 320);
        let cross = [
            i,
            i - usize::from(x > 0),
            i + usize::from(x < 319),
            i - 320 * usize::from(y > 0),
            i + 320 * usize::from(y < 191),
        ];
        if cross.iter().all(|&j| labels[j] == class) {
            for j in cross {
                out[j] = 255;
            }
        }
    }
    cv.resize(&out, 320, 1, (1280, 720), NEAREST)
}
