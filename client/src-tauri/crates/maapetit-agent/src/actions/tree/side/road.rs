use super::super::{
    mask::{H, SIZE, W},
    model::hud,
    ridge::lab,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Reason {
    None,
    Hidden,
    Stop,
    Edge,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct End {
    pub x: Option<f64>,
    pub reason: Reason,
    pub turn: Option<(i32, f64)>,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Tile {
    pub x: f64,
    pub width: usize,
    pub full: bool,
    pub side: i32,
}
#[derive(Clone, Debug)]
pub(super) struct Road {
    pub y: f64,
    pub k: f64,
    pub ends: [End; 2],
    pub feet: Vec<(i32, f64)>,
    pub tiles: Vec<Tile>,
    pub points: usize,
}
impl Road {
    pub fn skew(&self) -> f64 {
        (self.k / 0.75).atan().to_degrees()
    }
    pub fn end(&self, dir: i32) -> End {
        self.ends[usize::from(dir > 0)]
    }
    fn at(&self, x: f64) -> f64 {
        self.y + self.k * (x - 640.)
    }
}

type Color = [f64; 3];
fn score([l, a, b]: Color, [u, ua, ub]: Color, [d, da, db]: Color) -> Option<f64> {
    let contrast = l - u.max(d);
    if contrast <= 8. {
        return None;
    }
    let same = (ua - da).hypot(ub - db);
    let diff = (ua - a).hypot(ub - b).min((da - a).hypot(db - b));
    let rel = u.max(d) / l.max(1.);
    if !(same < 10.
        && (u - d).abs() < 30.
        && ua.min(da) - a > -4.
        && rel < 0.75
        && (diff > 12. || rel < 0.6))
    {
        let (ba, bb, sa, sb) = if u >= d {
            (ua, ub, da, db)
        } else {
            (da, db, ua, ub)
        };
        let dh = (bb.atan2(ba) - sb.atan2(sa)).to_degrees().abs();
        let (cb, cs, cl) = (ba.hypot(bb), sa.hypot(sb), a.hypot(b));
        if !((u - d).abs() < 70.
            && ba > 2.
            && bb > 8.
            && sb > 8.
            && dh.min(360. - dh) < 35.
            && cs > 0.3 * cb
            && cs < 0.95 * cb
            && cb - cl > 8.
            && cl < 0.8 * cs)
        {
            return None;
        }
    }
    Some(contrast + 0.6 * diff.min(40.) - 1.5 * same)
}
fn peaks<const N: usize>(
    n: usize,
    pixels: impl Fn(usize, usize) -> [u8; 3],
    blocked: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let mut sums = Vec::with_capacity(n + 1);
    let mut sum = [0.; 3];
    sums.push(sum);
    for i in 0..n {
        let row: [_; N] = std::array::from_fn(|j| pixels(i, j));
        for c in 0..3 {
            let mut v = row.map(|p| p[c]);
            v.sort_unstable();
            sum[c] += (v[N / 2] as f64 + v[N / 2 - 1] as f64) * 0.5 - if c > 0 { 128. } else { 0. };
        }
        sums.push(sum);
    }
    let avg = |lo: usize, hi: usize| {
        std::array::from_fn(|c| (sums[hi][c] - sums[lo][c]) / (hi - lo) as f64)
    };
    let mut hits = Vec::new();
    for i in 21..n - 21 {
        if !blocked(i) {
            if let Some(s) = score(avg(i - 3, i + 4), avg(i - 20, i - 6), avg(i + 7, i + 21)) {
                hits.push((i, s));
            }
        }
    }
    let mut out = Vec::new();
    while let Some(&(i, _)) = hits.iter().rev().max_by(|a, b| a.1.total_cmp(&b.1)) {
        out.push(i);
        if out.len() == 3 {
            break;
        }
        hits.retain(|(j, _)| i.abs_diff(*j) > 12);
    }
    out
}

// NumPy default_rng(1) uses PCG64, low half first, for bounded 32-bit samples.
fn pairs(n: usize) -> [(usize, usize); 400] {
    let mut state = 207833532711051698738587646355624148094u128;
    let mut high = None;
    let seq: [usize; 800] = std::array::from_fn(|_| loop {
        let x = high.take().unwrap_or_else(|| {
            state = state
                .wrapping_mul(47026247687942121848144207491837523525)
                .wrapping_add(194290289479364712180083596243593368443);
            let z = ((state ^ (state >> 64)) as u64).rotate_right((state >> 122) as u32);
            high = Some((z >> 32) as u32);
            z as u32
        });
        let v = x as u64 * n as u64;
        if v as u32 >= (n as u32).wrapping_neg() % n as u32 {
            break (v >> 32) as usize;
        }
    });
    std::array::from_fn(|i| (seq[i], seq[i + 400]))
}
type Point = (f64, f64);
fn fit(p: &[Point]) -> Option<(f64, f64, Vec<Point>)> {
    if p.len() < 8 {
        return None;
    }
    let mut best = 0.;
    let mut q = Vec::new();
    for (i, j) in pairs(p.len()) {
        let (x, y) = p[i];
        let dx = p[j].0 - x;
        if dx.abs() < 40. {
            continue;
        }
        let k = (p[j].1 - y) / dx;
        let y0 = y + k * (640. - x);
        if k.abs() > 0.25 || !(370.0..=545.).contains(&y0) {
            continue;
        }
        let good = || {
            p.iter()
                .copied()
                .filter(|&(x, y)| (y - y0 - k * (x - 640.)).abs() < 4.)
        };
        let s = good().count() as f64 - 0.001 * (y0 - 450.).abs();
        if s > best {
            best = s;
            q = good().collect();
        }
    }
    if q.len() < 8 {
        return None;
    }
    let regress = |q: &[Point]| {
        let x = q.iter().map(|p| p.0).sum::<f64>() / q.len() as f64;
        let y = q.iter().map(|p| p.1).sum::<f64>() / q.len() as f64;
        let k = q.iter().map(|p| (p.0 - x) * (p.1 - y)).sum::<f64>()
            / q.iter().map(|p| (p.0 - x).powi(2)).sum::<f64>();
        (y + k * (640. - x), k)
    };
    let (y, k) = regress(&q);
    let err = |p: &Point| (p.1 - y - k * (p.0 - 640.)).abs();
    q.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| err(a).total_cmp(&err(b))));
    q.dedup_by(|a, b| a.0 == b.0);
    let (y, k) = regress(&q);
    Some((y, k, q))
}

pub(super) struct Scene {
    colors: Vec<[u8; 3]>,
    busy: Vec<bool>,
}
impl Scene {
    pub fn new(bgr: &[u8]) -> Self {
        let mut colors = vec![[0; 3]; SIZE];
        let mut busy = vec![false; SIZE];
        let mut sums = vec![[0i32; 2]; W];
        let grey = |i: usize| {
            (1868 * bgr[3 * i] as i32
                + 9617 * bgr[3 * i + 1] as i32
                + 4899 * bgr[3 * i + 2] as i32
                + 8192)
                >> 14
        };
        for y in 1..H - 1 {
            for x in 1..W - 1 {
                let i = y * W + x;
                let pixel = std::array::from_fn(|c| {
                    let row = |i: usize| {
                        bgr[3 * i + c - 3] as u16
                            + 2 * bgr[3 * i + c] as u16
                            + bgr[3 * i + c + 3] as u16
                    };
                    ((row(i - W) + 2 * row(i) + row(i + W) + 8) >> 4) as u8
                });
                colors[i] = if x > 1
                    && bgr[3 * (i - W - 2)..3 * (i - W + 2)]
                        .chunks_exact(3)
                        .all(|p| p == pixel)
                    && bgr[3 * (i - 2)..3 * (i + 2)]
                        .chunks_exact(3)
                        .all(|p| p == pixel)
                    && bgr[3 * (i + W - 2)..3 * (i + W + 2)]
                        .chunks_exact(3)
                        .all(|p| p == pixel)
                {
                    colors[i - 1]
                } else {
                    lab(pixel)
                };
            }
            if !(246..694).contains(&y) {
                continue;
            }
            let (mut sum, mut sq) = (0, 0);
            for x in 0..W {
                let i = y * W + x;
                let a = grey(i);
                let b = if y >= 255 { grey(i - 9 * W) } else { 0 };
                sums[x][0] += a - b;
                sums[x][1] += a * a - b * b;
                sum += sums[x][0];
                sq += sums[x][1];
                if x >= 9 {
                    sum -= sums[x - 9][0];
                    sq -= sums[x - 9][1];
                }
                if x >= 8 && y >= 254 {
                    busy[i - 4 * W - 4] = 81 * sq - sum * sum >= 81 * 81 * 81;
                }
            }
        }
        Self { colors, busy }
    }
    fn vertical(&self, a: f64, b: f64, from: f64, to: f64) -> Option<(f64, f64)> {
        let (a, b) = (a.max(0.) as usize, b.min(W as f64) as usize);
        if b < a + 44 {
            return None;
        }
        let step = if to > from { 6 } else { -6 };
        let mut y = from as i32;
        let mut hits = Vec::new();
        let mut count = 0;
        while (to as i32 - y) * step > 0 {
            let row = y as usize;
            y += step;
            if row >= H - 6 || (270..=490).contains(&row) && a < 735 && b > 545 {
                continue;
            }
            if (row..row + 6)
                .map(|y| (a..b).filter(|&x| hud(x, y)).count())
                .sum::<usize>()
                * 10
                > 18 * (b - a)
            {
                continue;
            }
            count += 1;
            if let Some(&x) =
                peaks::<6>(b - a, |i, j| self.colors[(row + j) * W + a + i], |_| false).first()
            {
                hits.push((x + a) as f64);
            }
        }
        if hits.is_empty() {
            return None;
        }
        hits.sort_by(f64::total_cmp);
        let m = (hits[hits.len() / 2] + hits[(hits.len() - 1) / 2]) * 0.5;
        let fraction = hits.iter().filter(|x| (*x - m).abs() <= 10.).count() as f64 / count as f64;
        (fraction >= 0.5).then_some((fraction, m))
    }
    pub fn forward(&self) -> bool {
        self.vertical(530., 750., 266., 66.).is_some()
    }

    fn scan(&self, y: f64, k: f64, p: &[Point], dir: i32) -> End {
        let mut xs: Vec<_> = (0..W)
            .step_by(8)
            .filter(|&x| if dir > 0 { x >= 735 } else { x + 8 <= 545 })
            .collect();
        if dir < 0 {
            xs.reverse();
        }
        let occluded = |x: usize| {
            let center = y + k * (x as f64 - 636.);
            let lo = (center - 30.) as usize;
            let hi = ((center + 30.) as usize).min(H);
            hi <= lo
                || (lo..hi)
                    .map(|y| {
                        (x..x + 8)
                            .filter(|&x| self.busy[y * W + x] || hud(x, y))
                            .count()
                    })
                    .sum::<usize>()
                    * 5
                    >= 16 * (hi - lo)
        };
        let mut last = None;
        let mut prev = if dir > 0 { 735. } else { 545. };
        let mut seen = false;
        for &x in &xs {
            let cx = (x + 4) as f64;
            if !p.iter().any(|t| t.0 == cx) {
                continue;
            }
            seen = true;
            let gap = (cx - prev).abs();
            if gap > 300. {
                break;
            }
            if gap > 64. {
                let mid = xs
                    .iter()
                    .copied()
                    .filter(|&z| ((z + 4) as f64 - prev) * ((z + 4) as f64 - cx) < 0.);
                if mid.clone().filter(|&z| occluded(z)).count() * 2 < mid.count() {
                    break;
                }
            }
            prev = cx;
            last = Some(cx);
        }
        let reason = match last {
            None if !seen && xs.iter().take(6).any(|&x| occluded(x)) => Reason::Hidden,
            None => Reason::None,
            Some(c) if !(40.0..=1240.).contains(&c) => Reason::Edge,
            Some(c)
                if xs
                    .iter()
                    .copied()
                    .filter(|&x| ((x + 4) as f64 - c) * dir as f64 > 0.)
                    .take(6)
                    .filter(|&x| occluded(x))
                    .count()
                    >= 3 =>
            {
                Reason::Hidden
            }
            _ => Reason::Stop,
        };
        let mut turn = None;
        if let Some(c) = last.filter(|_| reason != Reason::Edge) {
            let center = y + k * (c - 640.);
            let extra = if reason == Reason::Hidden { 160. } else { 0. };
            let (lo, hi) = (
                c - 60. - if dir < 0 { extra } else { 0. },
                c + 60. + if dir > 0 { extra } else { 0. },
            );
            let mut best = 0.;
            for d in [1, -1] {
                if let Some((f, x)) =
                    self.vertical(lo, hi, center - 35. * d as f64, center - 220. * d as f64)
                {
                    if f > best {
                        turn = Some((d, x));
                        best = f;
                    }
                }
            }
        }
        End {
            x: last,
            reason,
            turn,
        }
    }
    pub fn see(&self) -> Option<Road> {
        let mut candidates = [Vec::new(), Vec::new(), Vec::new()];
        for x in (0..W).step_by(8).filter(|&x| x + 8 <= 545 || x >= 735) {
            let hits = peaks::<8>(
                245,
                |i, j| self.colors[(345 + i) * W + x + j],
                |i| (x..x + 8).filter(|&x| hud(x, i + 345)).count() > 4,
            );
            for (out, y) in candidates.iter_mut().zip(hits) {
                out.push(((x + 4) as f64, (y + 345) as f64));
            }
        }
        let (y, k, p) = fit(&candidates.concat())?;
        let ends = [-1, 1].map(|d| self.scan(y, k, &p, d));
        let feet = [(1, 266., 106.), (-1, 494., 654.)]
            .into_iter()
            .filter_map(|(d, a, b)| self.vertical(530., 750., a, b).map(|(_, x)| (d, x)))
            .collect();
        let mut road = Road {
            y,
            k,
            ends,
            feet,
            tiles: Vec::new(),
            points: p.len(),
        };
        let mut white = Vec::new();
        for (x, _) in p {
            let i = (road.at(x).round_ties_even() as usize) * W + x as usize;
            for row in [i - W, i, i + W] {
                for j in [row - 2, row, row + 2] {
                    white.push(self.colors[j]);
                }
            }
        }
        let line = std::array::from_fn(|c| {
            white.sort_unstable_by_key(|v| v[c]);
            (white[white.len() / 2][c] as f64 + white[(white.len() - 1) / 2][c] as f64) * 0.5
        });
        for side in [1, -1] {
            self.tiles(&mut road, line, side);
        }
        Some(road)
    }
    fn tiles(&self, r: &mut Road, [l, a, b]: Color, side: i32) {
        let mut unknown = [false; W];
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for x in 0..W {
            let y = (r.at(x as f64) - 67. * side as f64).round_ties_even() as i32;
            let (mut seen, mut sand, mut player) = (0, 0, 0);
            for j in y - 22..y + 22 {
                if !(0..H as i32).contains(&j) {
                    continue;
                }
                let j = j as usize;
                if (545..735).contains(&x) && (270..490).contains(&j) {
                    player += 1;
                    continue;
                }
                if hud(x, j) {
                    continue;
                }
                seen += 1;
                let i = j * W + x;
                let [v, s, t] = self.colors[i].map(f64::from);
                if !self.busy[i] && v >= 0.5 * l && v <= 1.1 * l && s >= a - 6. && t >= b + 12. {
                    sand += 1;
                }
            }
            unknown[x] = seen < 11 || player > 22;
            if unknown[x] || sand * 100 < 35 * seen {
                continue;
            }
            if let Some((_, end)) = runs.last_mut().filter(|(_, end)| x <= *end + 8) {
                *end = x + 1;
            } else {
                runs.push((x, x + 1));
            }
        }
        for (start, end) in runs {
            let width = end - start;
            let mut x = (start + end) as f64 / 2.;
            if x < r.ends[0].x.unwrap_or(545.) - 60. || x > r.ends[1].x.unwrap_or(735.) + 60. {
                continue;
            }
            let left = start > 0 && unknown[start - 1];
            let right = end < W && unknown[end];
            let full = !(left || right || start <= 1 || end >= W - 1);
            if full {
                if !(45..=135).contains(&width) {
                    continue;
                }
            } else {
                if !(22..135).contains(&width)
                    || width < 34
                        && (left && start.abs_diff(735) <= 3 || right && end.abs_diff(545) <= 3)
                {
                    continue;
                }
                if width < 45 {
                    x = if right || end >= W - 1 {
                        start as f64 + 45.
                    } else {
                        end as f64 - 45.
                    };
                }
            }
            r.tiles.push(Tile {
                x,
                width,
                full,
                side,
            });
        }
    }
}
#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_road() {
    use serde_json::{json, Value};
    let path = std::env::var_os("TREE_ORACLE")
        .expect("set TREE_ORACLE to the blind JSON trace in the replay directory");
    let dir = std::path::Path::new(&path).parent().unwrap();
    let cases: Vec<Value> =
        serde_json::from_slice(&std::fs::read(dir.join("side.json")).unwrap()).unwrap();
    let mut diffs = Vec::new();
    for (i, want) in cases.iter().enumerate() {
        let bytes = std::fs::read(dir.join(format!("side{i}.bgr"))).unwrap();
        let Some(r) = Scene::new(&bytes).see() else {
            if !want.is_null() {
                diffs.push(i);
            }
            continue;
        };
        let ends = r.ends.map(|e| {
            json!([
                e.x,
                format!("{:?}", e.reason).to_lowercase(),
                e.turn.map(|(d, _)| if d == 1 { "up" } else { "down" }),
                e.turn.map(|(_, x)| x)
            ])
        });
        let tiles = r
            .tiles
            .iter()
            .map(|t| json!([t.x, t.width, if t.full { "full" } else { "part" }, t.side]))
            .collect::<Vec<_>>();
        if (r.y - want[0].as_f64().unwrap()).abs() > 1e-6
            || (r.k - want[1].as_f64().unwrap()).abs() > 1e-6
            || ends[0] != want[2]
            || ends[1] != want[3]
            || json!(tiles) != want[4]
        {
            eprintln!("case {i}: {} vs {want}", json!([r.y, r.k, ends, tiles]));
            diffs.push(i);
        }
    }
    assert!(diffs.is_empty(), "{diffs:?}");
}
