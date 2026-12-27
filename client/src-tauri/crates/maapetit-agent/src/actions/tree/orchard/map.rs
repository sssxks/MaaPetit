use super::super::mask::{self, Region};
use super::{
    register::{self, Features, Matrix},
    *,
};
use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};

pub(super) fn inside(x: usize, y: usize) -> bool {
    (78..560).contains(&y) && (84..1172).contains(&x) && (y < 475 || x >= 470)
}
pub(super) fn open(f: &[u8], view: super::super::view::View) -> bool {
    let (sx, sy) = view.scale();
    let x = |n: f64| (n * sx).round_ties_even() as usize;
    let y = |n: f64| (n * sy).round_ties_even() as usize;
    let orange = |p: &[u8]| p[2] > 180 && p[1] > 110 && p[0] < 150;
    let white = |p: &[u8]| p.iter().all(|&v| v > 200);
    let ratio = |l: usize, t: usize, r: usize, b: usize, pred: fn(&[u8]) -> bool| {
        let hits = (t..b)
            .map(|j| {
                f[(j * 1280 + l) * 3..(j * 1280 + r) * 3]
                    .chunks_exact(3)
                    .filter(|p| pred(p))
                    .count()
            })
            .sum::<usize>();
        hits as f64 / ((b - t) * (r - l)) as f64
    };
    ratio(x(50.), 720 - y(111.), x(380.), 720 - y(66.), orange) > 0.04
        && ratio(1280 - x(100.), y(10.), 1280 - x(30.), y(72.), white) > 0.016
}
fn plates(frame: &[u8], bottom: bool) -> Vec<Region> {
    let mut data = vec![0; mask::SIZE];
    for (i, p) in frame.chunks_exact(3).enumerate() {
        let (x, y) = (i % 1280, i / 1280);
        if !(if bottom {
            (552..620).contains(&y)
        } else {
            (72..560).contains(&y) && (85..1180).contains(&x) && (y < 480 || x >= 450)
        }) || p.iter().any(|&v| v < 167)
        {
            continue;
        }
        for row in y - 1..=y + 2 {
            data[row * 1280 + x.saturating_sub(3)..row * 1280 + (x + 5).min(1280)].fill(1);
        }
    }
    let mut out = Vec::new();
    mask::components(data, |r, _| {
        if (12..=230).contains(&r.w) && (6..=36).contains(&r.h) {
            out.push(r)
        }
    });
    out
}
pub(super) fn bottom(frame: &[u8], hint: Point) -> bool {
    plates(frame, true).iter().any(|r| {
        (45..=120).contains(&r.w)
            && (9..=30).contains(&r.h)
            && (r.x as f64 + 0.5 * r.w as f64 - hint.0).abs() < 85.
    })
}
pub(super) fn player(frame: &[u8], near: Option<Point>) -> Result<Point> {
    let mut choices = Vec::new();
    for r in plates(frame, false) {
        if !(21..=190).contains(&r.w) || !(9..=30).contains(&r.h) {
            continue;
        }
        let p = Point(
            r.x as f64 + 0.5 * r.w as f64,
            r.y as f64 + 0.5 * r.h as f64 + 37.,
        );
        if near.is_some_and(|q| q.dist(p) >= 85.) {
            continue;
        }
        if p.0 > 175. && p.0 < 1080. && p.1 > 150. && p.1 < 530. && (45..=120).contains(&r.w) {
            choices.push(p);
            continue;
        }
        let mut orange = vec![0; mask::SIZE];
        for y in p.1 as usize - 20..p.1 as usize + 21 {
            for x in p.0 as usize - 30..p.0 as usize + 31 {
                let i = y * 1280 + x;
                let v = &frame[3 * i..];
                let [h, s, l] =
                    super::super::super::template::hsv(v[2] as i32, v[1] as i32, v[0] as i32);
                if (h <= 21 || h >= 176) && s >= 105 && l >= 160 && v[2] as i32 - v[0] as i32 >= 65
                {
                    orange[i] = 1;
                }
            }
        }
        mask::components(orange, |a, _| {
            if (7..=35).contains(&a.w)
                && (7..=35).contains(&a.h)
                && a.area >= 40
                && Point(a.cx, a.cy).dist(p) <= 15.
            {
                choices.push(p);
            }
        });
    }
    if let [p] = choices.as_slice() {
        Ok(*p)
    } else {
        Err("地图上的角色标记不唯一，请移开遮挡或调整地图范围")
    }
}
fn clean(frame: &[u8]) -> Vec<u8> {
    let mut out = frame.to_vec();
    for (i, p) in out.chunks_exact_mut(3).enumerate() {
        if !inside(i % 1280, i / 1280) {
            p.fill(0);
        }
    }
    for r in plates(frame, false) {
        let mid = r.x + r.w / 2;
        let radius = 80.max(r.w / 2 + 10);
        for j in r.y - 8..r.y + r.h + 8 {
            out[3 * (j * 1280 + mid.saturating_sub(radius))
                ..3 * (j * 1280 + (mid + radius + 1).min(1280))]
                .fill(0);
        }
    }
    out
}

pub(super) fn candidates(frame: &[u8]) -> Vec<Point> {
    const STRIDE: usize = 1281;
    let mut sums = vec![[0i32; 2]; STRIDE * 721];
    for y in 0..580 {
        let (mut g, mut c) = (0, 0);
        for x in 0..1280 {
            let p = &frame[(y * 1280 + x) * 3..];
            let i = (y + 1) * STRIDE + x + 1;
            g += p[1] as i32;
            c += p[1] as i32 - p[0].max(p[2]) as i32;
            sums[i] = [g + sums[i - STRIDE][0], c + sums[i - STRIDE][1]];
        }
    }
    let mean = |x: usize, y: usize, w: usize, h: usize, c: usize| {
        let i = (y - h / 2) * STRIDE + x - w / 2;
        let j = i + h * STRIDE;
        (sums[j + w][c] - sums[j][c] - sums[i + w][c] + sums[i][c]) as f32 / (w * h) as f32
    };
    let mut score = vec![0f32; mask::SIZE];
    for y in 76..551 {
        for x in 83..1170 {
            score[y * 1280 + x] = mean(x, y, 13, 8, 0) - mean(x, y + 16, 12, 5, 0);
        }
    }
    let mut out = Vec::new();
    for y in 86..541 {
        for x in 93..1160 {
            let v = score[y * 1280 + x];
            if v <= 43. || x < 470 && y > 465 || mean(x, y, 12, 9, 1) <= 8. {
                continue;
            }
            if (y - 10..=y + 10).all(|j| {
                score[j * 1280 + x - 10..=j * 1280 + x + 10]
                    .iter()
                    .all(|&s| s <= v)
            }) {
                out.push(Point(x as f64 + 1., y as f64 + 3.));
            }
        }
    }
    out
}
fn crown(img: &[u8], point: Point) -> bool {
    let [x, y] = point.canvas();
    if !(22..W as i32 - 22).contains(&x) || !(20..H as i32 - 18).contains(&y) {
        return false;
    }
    let sample = |dx: i32, dy: i32| {
        let mut sum = [0.; 3];
        let mut n = 0f64;
        for j in y + dy - 4..y + dy + 4 {
            for i in x + dx - 5..=x + dx + 5 {
                let p = &img[3 * (j as usize * W + i as usize)..];
                if p[1] > 0 {
                    n += 1.;
                    for c in 0..3 {
                        sum[c] += p[c] as f64;
                    }
                }
            }
        }
        sum.map(|s| s / n.max(1.))
    };
    let [b, t, r] = sample(0, -1);
    let [blue, base, red] = sample(0, 14);
    let contrast = t - base;
    if base == 0.
        || contrast < 18f64.max(0.45 * t)
        || t < r.max(b) + 5.
        || red.max(blue) > 1.4 * base
        || r < 0.55 * t && sample(0, -15)[1] > 0.85 * t
    {
        return false;
    }
    [-16, 16].into_iter().all(|dx| {
        let side = sample(dx, 14)[1];
        side == 0.
            || side >= 0.7 * base
                && (sample(dx, -1)[1] - side <= 0.85 * contrast || side >= 1.2 * base)
    })
}
fn png(bgr: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
    let mut rgb = bgr.to_vec();
    for p in rgb.chunks_exact_mut(3) {
        p.swap(0, 2);
    }
    let mut buf = Vec::new();
    PngEncoder::new(&mut buf)
        .write_image(&rgb, w as u32, h as u32, ExtendedColorType::Rgb8)
        .map_err(|_| IO)?;
    Ok(buf)
}
fn encode(data: &[u8]) -> String {
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let n = u32::from_be_bytes([
            0,
            group[0],
            *group.get(1).unwrap_or(&0),
            *group.get(2).unwrap_or(&0),
        ]);
        for i in 0..4 {
            out.push(if i > group.len() {
                '='
            } else {
                table[((n >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}
pub(super) struct Atlas {
    base: Vec<u8>,
    canvas: Vec<u8>,
    pub views: Vec<(Features, Matrix)>,
    points: Vec<Point>,
}
impl Atlas {
    pub fn new(first: &[u8]) -> Self {
        let mut atlas = Self {
            base: clean(first),
            canvas: vec![0; W * H * 3],
            views: Vec::new(),
            points: Vec::new(),
        };
        atlas.add(first);
        atlas
    }
    fn remember(&mut self, p: Point) {
        if self.points.iter().all(|q| p.dist(*q) >= 15.) {
            self.points.push(p);
        }
    }
    pub fn add(&mut self, frame: &[u8]) {
        let img = clean(frame);
        if !self.views.is_empty() {
            let (mut shared, mut diff) = (0, 0);
            let mut fill = Vec::new();
            for (i, (a, b)) in self
                .base
                .chunks_exact(3)
                .zip(img.chunks_exact(3))
                .enumerate()
            {
                if b[1] == 0 {
                    continue;
                }
                if a[1] > 0 {
                    shared += 1;
                    if (0..3).any(|c| a[c].abs_diff(b[c]) > 22) {
                        diff += 1;
                    }
                }
                let j = 3 * ((i / 1280 + OY as usize) * W + i % 1280 + OX as usize);
                if self.canvas[j + 1] == 0 {
                    fill.push((i, j));
                }
            }
            if shared >= 300000 && diff * 100 <= 6 * shared {
                if fill.len() > 120 {
                    for &(i, j) in &fill {
                        self.canvas[j..j + 3].copy_from_slice(&img[3 * i..3 * i + 3]);
                    }
                    for p in candidates(frame) {
                        if fill
                            .binary_search_by_key(&(p.1 as usize * 1280 + p.0 as usize), |r| r.0)
                            .is_ok()
                        {
                            self.remember(p);
                        }
                    }
                }
                return;
            }
        }
        let feature = Features::extract(&img);
        let mut transform = Matrix::ID;
        if !self.views.is_empty() {
            let origin = Point(640., 360.);
            let mut found = false;
            for (features, prev) in self.views[..1].iter().chain(self.views[1..].iter().rev()) {
                let Ok(m) = features.register(&feature) else {
                    continue;
                };
                transform = prev.compose(m);
                let Ok(q) = transform.project(origin) else {
                    continue;
                };
                if self.views.iter().any(|v| v.1.apply(origin).dist(q) < 45.) {
                    return;
                }
                if transform.project(Point(100., 100.)).is_ok()
                    && transform.project(Point(1150., 540.)).is_ok()
                {
                    found = true;
                    break;
                }
            }
            if !found {
                return;
            }
        }
        self.views.push((feature, transform));
        let inv = transform.inverse();
        let corners = [
            Point(84., 78.),
            Point(1172., 78.),
            Point(84., 560.),
            Point(1172., 560.),
        ]
        .map(|p| transform.apply(p).canvas());
        let range = |axis: usize, limit: usize| {
            let lo = corners.iter().map(|p| p[axis]).min().unwrap();
            let hi = corners.iter().map(|p| p[axis]).max().unwrap();
            lo.saturating_sub(1).max(0) as usize..(hi.saturating_add(2).max(0) as usize).min(limit)
        };
        for y in range(1, H) {
            for x in range(0, W) {
                let i = 3 * (y * W + x);
                if self.canvas[i + 1] > 0 {
                    continue;
                }
                let q = inv.apply(Point(x as f64 - OX as f64, y as f64 - OY as f64));
                if !(0.0..1279.).contains(&q.0) || !(0.0..719.).contains(&q.1) {
                    continue;
                }
                let j = 3 * (q.1 as usize * 1280 + q.0 as usize);
                let (u, v) = (q.0.fract(), q.1.fract());
                for c in 0..3 {
                    let row = |j: usize| img[j + c] as f64 * (1. - u) + img[j + c + 3] as f64 * u;
                    self.canvas[i + c] =
                        (row(j) * (1. - v) + row(j + 3840) * v).round_ties_even() as u8;
                }
            }
        }
        for p in candidates(frame) {
            if img[3 * (p.1 as usize * 1280 + p.0 as usize) + 1] > 0 {
                if let Ok(q) = transform.project(p) {
                    self.remember(q);
                }
            }
        }
    }
    pub fn publish(&self, dir: &Path, start: Point) -> Result<(String, usize)> {
        let base = png(&self.base, 1280, 720)?;
        let atlas = png(&self.canvas, W, H)?;
        let token = version(&base, &atlas);
        write(&dir.join("base.png"), &base)?;
        write(&dir.join("atlas.png"), &atlas)?;
        let points: Vec<_> = self
            .points
            .iter()
            .filter(|&&p| crown(&self.canvas, p))
            .map(|p| p.canvas())
            .collect();
        picker(
            dir,
            json!({"version":token,"image":encode(&atlas),"points":points,"start":start.canvas(),"origin":[OX,OY],"views":self.views.len()}),
        )?;
        Ok((token, points.len()))
    }
}
fn stationary(base: &[u8], frame: &[u8]) -> Option<(i32, i32)> {
    // Coarse sampling rejects distant offsets before the full three-channel correlation.
    let score = |dx: i32, dy: i32, step: usize| {
        let (mut sx, mut sy, mut xx, mut yy, mut xy, mut count) =
            ([0.; 3], [0.; 3], 0., 0., 0., 0.);
        for y in (200..360).step_by(step) {
            for x in (531..794).step_by(step) {
                let a = 3 * (y * 1280 + x) as usize;
                let b = 3 * ((y + dy) * 1280 + x + dx) as usize;
                count += 1.;
                for c in 0..3 {
                    let (u, v) = (base[a + c] as f64, frame[b + c] as f64);
                    sx[c] += u;
                    sy[c] += v;
                    xx += u * u;
                    yy += v * v;
                    xy += u * v;
                }
            }
        }
        let variance = xx / (count * 3.) - (sx.iter().sum::<f64>() / (count * 3.)).powi(2);
        for c in 0..3 {
            xx -= sx[c] * sx[c] / count;
            yy -= sy[c] * sy[c] / count;
            xy -= sx[c] * sy[c] / count;
        }
        if variance <= 100. {
            0.
        } else {
            xy / (xx * yy).sqrt()
        }
    };
    let mut best = (0., 0, 0);
    for dy in -8..=8 {
        for dx in -8..=8 {
            let s = score(dx, dy, 6);
            if s > best.0 {
                best = (s, dx, dy);
            }
        }
    }
    (best.0 >= 0.75 && score(best.1, best.2, 1) >= 0.88).then_some((best.1, best.2))
}
fn locate(base: &[u8], frame: &[u8], goal: Option<Point>) -> Result<Point> {
    if let Some((x, y)) = stationary(base, frame) {
        let p = player(frame, goal)?;
        return Ok(Point(p.0 - x as f64, p.1 - y as f64));
    }
    let m = Features::extract(base).register(&Features::extract(frame))?;
    let p = player(frame, None)?;
    let mut q = m.project(p)?;
    if q.dist(p) > 45. {
        q = register::refine(base, frame, p, m)?;
    }
    if goal.is_some_and(|g| q.dist(g) > 85.) {
        return Err("地图位置变化过大");
    }
    Ok(q)
}
pub(super) fn position(
    base: &[u8],
    atlas: &[u8],
    frame: &[u8],
    goal: Option<Point>,
    hints: &[Point],
) -> Result<Point> {
    let first = locate(base, frame, goal);
    let hints = if goal.is_some() {
        goal.as_slice()
    } else {
        hints
    };
    if first.is_ok() || hints.is_empty() {
        return first;
    }
    let mut matched: Option<Point> = None;
    let mut windows: Vec<(i32, i32)> = Vec::new();
    for p in hints {
        let [u, v] = p.canvas();
        let (x, y) = ((u - 640).clamp(0, 2 * OX), (v - 360).clamp(0, 2 * OY));
        if windows
            .iter()
            .any(|(u, v)| (x - u).abs() <= 280 && (y - v).abs() <= 110)
        {
            continue;
        }
        windows.push((x, y));
        let mut patch = Vec::with_capacity(1280 * 720 * 3);
        for j in y..y + 720 {
            let i = 3 * (j as usize * W + x as usize);
            patch.extend_from_slice(&atlas[i..i + 3840]);
        }
        let Ok(q) = locate(&patch, frame, None) else {
            continue;
        };
        let at = Point(q.0 + (x - OX) as f64, q.1 + (y - OY) as f64);
        if !hints.iter().any(|&h| at.dist(h) <= 85.) {
            continue;
        }
        if matched.is_some_and(|p| p.dist(at) > 5.) {
            return Err("地图边缘定位不唯一");
        }
        matched = Some(at);
    }
    matched.ok_or("人物偏离规划路径或地图边缘无法定位")
}

#[test]
fn translated_map_rejects_flat_or_ambiguous_frames() {
    let mut seed = 7u32;
    let mut base = vec![0; mask::SIZE * 3];
    for p in base.chunks_exact_mut(3) {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        p.fill(1 + ((seed >> 24) % 160) as u8);
    }
    let mut live = vec![0; base.len()];
    for y in 0..618 {
        let i = 3840 * y;
        let j = i + 3 * (102 * 1280 + 384);
        live[j..j + 3 * 896].copy_from_slice(&base[i..i + 3 * 896]);
    }
    let features = Features::extract(&base);
    let m = features.register(&Features::extract(&live)).unwrap();
    assert!(
        m.project(Point(888., 314.))
            .unwrap()
            .dist(Point(504., 212.))
            < 0.01
    );
    assert!(features
        .register(&Features::extract(&vec![0; base.len()]))
        .is_err());
    assert!(player(&base, None).is_err());
}

#[cfg(test)]
#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_map() {
    let path = std::env::var_os("TREE_ORACLE").unwrap();
    let root = std::path::Path::new(&path).parent().unwrap();
    let file = |s: &str| std::fs::read(root.join(s)).unwrap();
    type FrameCase = (Option<[f64; 2]>, Vec<[f64; 2]>);
    let cases: Vec<FrameCase> = serde_json::from_slice(&file("maps.json")).unwrap();
    for (i, (mark, points)) in cases.into_iter().enumerate() {
        let f = file(&format!("map{i}.bgr"));
        assert_eq!(player(&f, None).ok().map(Point::coords), mark, "player {i}");
        let actual = candidates(&f);
        assert_eq!(actual.len(), points.len(), "trees {i}");
        for (p, want) in actual.into_iter().zip(points) {
            assert_eq!(p.coords(), want, "tree {i}");
        }
    }
    let base = file("base.bgr");
    let drag = file("drag.bgr");
    let registered = Features::extract(&base)
        .register(&Features::extract(&drag))
        .unwrap();
    let p = registered.project(player(&drag, None).unwrap()).unwrap();
    assert!(
        p.dist(Point(641.0036484828432, 281.50588614413516)) < 1.,
        "{p:?}"
    );
    // The task additionally requires nearby crowns for large displacements.
    assert_eq!(
        locate(&base, &drag, Some(Point(640., 281.))),
        Err("拖图后附近的树冠参照不足")
    );
    let p = locate(
        &file("trees_base.bgr"),
        &file("trees_drag.bgr"),
        Some(Point(640., 281.)),
    )
    .unwrap();
    assert!(p.dist(Point(646.5, 281.5)) < 1., "{p:?}");
}
