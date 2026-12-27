use super::{
    super::template::hsv,
    light::Light,
    mask::{self, player, H, SIZE, W},
    model::hud,
};

struct Scene {
    colors: Vec<[u8; 3]>,
    soil: Vec<u8>,
    line: Vec<u8>,
    loose: Vec<u8>,
    light: Light,
}

fn clean(mut mask: Vec<u8>) -> Vec<u8> {
    for (i, v) in mask.iter_mut().enumerate() {
        if *v != 0 && hud(i % W, i / W) {
            *v = 0
        }
    }
    mask::filter(mask, |r| r.area >= 250 && r.w.max(r.h) >= 50)
}

impl Scene {
    fn segment(bgr: &[u8], light: Light) -> Self {
        let colors: Vec<_> = bgr
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[b, g, r]| hsv(r.into(), g.into(), b.into()))
            .collect();
        let mut base: Vec<_> = colors.iter().map(|p| p[2]).collect();
        let mut tmp = vec![0; SIZE];
        mask::morph(&mut base, &mut tmp, 20, 20, false);
        mask::morph(&mut base, &mut tmp, 20, 20, true);
        let soil: Vec<_> = colors
            .iter()
            .map(|&p| u8::from(light.soil(p)) * 255)
            .collect();
        let mut seed = vec![0; SIZE];
        let mut loose = vec![0; SIZE];
        let mut rest = Vec::new();
        for (i, (&p, &floor)) in colors.iter().zip(&base).enumerate() {
            if p[2].saturating_sub(floor) < 60 || !light.candidate(p) {
                continue;
            }
            let (x, y) = (i % W, i / W);
            let left = soil[i - x.min(23)..=i].contains(&255);
            let right = soil[i..=i + (W - 1 - x).min(23)].contains(&255);
            if left || right {
                loose[i] = 255;
            }
            if left && right
                || ((0..=y.min(23)).any(|d| soil[i - d * W] != 0)
                    && (0..=(H - 1 - y).min(23)).any(|d| soil[i + d * W] != 0))
            {
                seed[i] = 255;
            } else {
                rest.push(i)
            }
        }
        for _ in 0..4 {
            let mut add = Vec::new();
            rest.retain(|&i| {
                let (x, y) = (i % W, i / W);
                let found = (y.saturating_sub(2)..=(y + 2).min(H - 1)).any(|r| {
                    seed[r * W + x.saturating_sub(2)..=r * W + (x + 2).min(W - 1)].contains(&255)
                });
                if found {
                    add.push(i)
                }
                !found
            });
            if add.is_empty() {
                break;
            }
            for i in add {
                seed[i] = 255;
            }
        }
        Self {
            colors,
            soil,
            line: clean(seed),
            loose,
            light,
        }
    }
    fn night(&self, line: &[u8]) -> bool {
        if self.light.dusk {
            return false;
        }
        let mut hues = Vec::new();
        let mut sats = Vec::new();
        for (i, &v) in line.iter().enumerate() {
            if v != 0 {
                hues.push(self.colors[i][0]);
                sats.push(self.colors[i][1]);
            }
        }
        hues.len() >= 200 && median(&mut sats) > 70. && (96.0..=116.).contains(&median(&mut hues))
    }
    fn soil_sv(&self, leg: Leg) -> Option<(f64, f64)> {
        if !self.light.dusk {
            return None;
        }
        let (mut sat, mut val) = (Vec::new(), Vec::new());
        for y in 190..670 {
            let center = leg.x(y as f64);
            for x in (center - 40.).ceil() as usize..=(center + 40.).floor() as usize {
                if x >= W || (x as f64 - center).abs() < 6. || player(x, y) {
                    continue;
                }
                let i = y * W + x;
                if self.line[i] == 0 && self.soil[i] > 0 {
                    sat.push(self.colors[i][1]);
                    val.push(self.colors[i][2]);
                }
            }
        }
        (sat.len() >= 400).then(|| (median(&mut sat), median(&mut val)))
    }
    fn tiles(&self, leg: Leg, night: bool, ai: Option<Vec<u8>>) -> Vec<Tile> {
        let neural = ai.is_some();
        let mut window = Vec::new();
        let mask = if let Some(mask) = ai {
            split(mask)
        } else {
            let soil = self.soil_sv(leg);
            let mut mask = vec![0; SIZE];
            window.reserve(SIZE);
            for (&p, v) in self.colors.iter().zip(&mut mask) {
                let (sand, inside) = self.light.sand(p, night, soil);
                *v = u8::from(sand) * 255;
                window.push(inside);
            }
            let mut tmp = vec![0; SIZE];
            for dilate in [false, true] {
                mask::morph(&mut mask, &mut tmp, 2, 2, dilate)
            }
            for (i, v) in mask.iter_mut().enumerate() {
                if *v > 0 && (player(i % W, i / W) || hud(i % W, i / W)) {
                    *v = 0
                }
            }
            mask
        };
        let (min, side, fill) = if neural {
            (280, 16, 0.36)
        } else {
            (450, 22, 0.45)
        };
        let mut tiles = Vec::new();
        mask::components(mask, |r, pts| {
            if r.area < min || r.w > 130 || r.h > 100 {
                return;
            }
            let partial = r.area < 1200;
            let dy = r.cy - 450.;
            if partial
                && (!neural && self.light.dusk
                    || r.w.min(r.h) < side
                    || (r.area as f64) < fill * (r.w * r.h) as f64
                    || dy > 80.)
            {
                return;
            }
            if !neural && (night || self.light.dusk) {
                let mut tinted: Vec<_> = pts
                    .iter()
                    .filter_map(|&i| (self.colors[i][1] >= 20).then_some(self.colors[i][0]))
                    .collect();
                if 2 * tinted.len() >= r.area && (106.0..=160.).contains(&median(&mut tinted)) {
                    return;
                }
                if self.light.dusk
                    && r.w <= 40
                    && 4 * r.h >= 7 * r.w
                    && 2 * pts.iter().filter(|&&i| window[i]).count() < r.area
                {
                    return;
                }
            }
            let off = r.cx - leg.x(r.cy);
            let side = if off.abs() <= 40. && !partial {
                0
            } else if (45.0..=170.).contains(&off.abs()) {
                off.signum() as i32
            } else {
                return;
            };
            tiles.push(Tile {
                dx: r.cx - 640.,
                dy,
                side,
                area: r.area,
                left: r.x,
                right: r.x + r.w,
            });
        });
        tiles.sort_by(|a, b| a.dy.total_cmp(&b.dy));
        tiles
    }
}

fn split(mut mask: Vec<u8>) -> Vec<u8> {
    let mut oversized = Vec::new();
    mask::components(mask.clone(), |r, pts| {
        if (r.w > 130 || r.h > 100) && r.w <= 260 && r.h <= 200 {
            oversized.push((r, pts.to_vec()))
        }
    });
    for (r, pts) in oversized {
        let mut local = vec![0u8; r.w * r.h];
        for &i in &pts {
            local[(i / W - r.y) * r.w + i % W - r.x] = 255;
        }
        for _ in 0..3 {
            let mut next = local.clone();
            for y in 0..r.h {
                for x in 0..r.w {
                    if local[y * r.w + x] == 0 {
                        continue;
                    }
                    for row in y.saturating_sub(2)..=(y + 2).min(r.h - 1) {
                        let d = if y.abs_diff(row) == 2 { 0 } else { 2 };
                        if local[row * r.w + x.saturating_sub(d)..=row * r.w + (x + d).min(r.w - 1)]
                            .contains(&0)
                        {
                            next[y * r.w + x] = 0;
                            break;
                        }
                    }
                }
            }
            local = next;
            let mut eroded = vec![0; SIZE];
            for &i in &pts {
                eroded[i] = local[(i / W - r.y) * r.w + i % W - r.x];
            }
            let mut valid = 0;
            mask::components(eroded, |b, _| {
                if b.area >= 280 && b.w <= 130 && b.h <= 100 {
                    valid += 1
                }
            });
            if valid >= 2 {
                for &i in &pts {
                    mask[i] = local[(i / W - r.y) * r.w + i % W - r.x];
                }
                break;
            }
        }
    }
    mask
}

fn median(xs: &mut [u8]) -> f64 {
    xs.sort_unstable();
    (f64::from(xs[xs.len() / 2]) + f64::from(xs[(xs.len() - 1) / 2])) * 0.5
}
#[derive(Debug, Clone, Copy)]
struct Tile {
    dx: f64,
    dy: f64,
    side: i32,
    area: usize,
    left: usize,
    right: usize,
}
#[derive(Debug, Clone, Copy)]
struct Leg {
    base: f64,
    slope: f64,
    rows: usize,
}
impl Leg {
    const CENTER: Self = Self {
        base: 640.,
        slope: 0.,
        rows: 0,
    };
    fn x(self, y: f64) -> f64 {
        self.base + self.slope * (y - 450.)
    }
}

fn runs(row: &[u8], start: usize, end: usize, mut visit: impl FnMut(usize, usize)) {
    let mut x = start;
    while x < end {
        if row[x] == 0 {
            x += 1;
            continue;
        }
        let a = x;
        while x < end && row[x] != 0 {
            x += 1;
        }
        visit(a, x);
    }
}

// The Python host samples every n/40-th run *after* NumPy 1.26 argsort.
// Multiple runs at the same y are common at junctions. A stable ordering
// changes which x enters a sample, and can select a different road.
fn order_runs(pts: &mut [(f64, f64)], depth: u32) {
    if pts.len() <= 16 || depth == 0 {
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        return;
    }
    let last = pts.len() - 1;
    let mid = last / 2;
    for (i, j) in [(0, mid), (0, last), (mid, last)] {
        if pts[i].0 > pts[j].0 {
            pts.swap(i, j);
        }
    }
    let pivot = pts[mid].0;
    pts.swap(mid, last - 1);
    let (mut left, mut right) = (1, last - 2);
    loop {
        while pts[left].0 < pivot {
            left += 1;
        }
        while pts[right].0 > pivot {
            right -= 1;
        }
        if left >= right {
            break;
        }
        pts.swap(left, right);
        left += 1;
        right -= 1;
    }
    pts.swap(left, last - 1);
    order_runs(&mut pts[..left], depth - 1);
    order_runs(&mut pts[left + 1..], depth - 1);
}

#[test]
fn equal_row_sampling_order() {
    let mut points: Vec<_> = (0..24).map(|i| ((i / 4) as f64, i as f64)).collect();
    order_runs(&mut points, 8);
    assert_eq!(
        points.iter().map(|p| p.1 as usize).collect::<Vec<_>>(),
        [0, 1, 2, 3, 4, 5, 6, 7, 10, 11, 8, 9, 12, 13, 14, 15, 16, 17, 18, 19, 22, 20, 21, 23]
    );
}
impl Leg {
    fn fit(pts: &[(f64, f64)]) -> Option<Self> {
        let mut sorted;
        let pts = if pts.windows(2).any(|p| p[0].0 >= p[1].0) {
            sorted = pts.to_vec();
            order_runs(&mut sorted, 2 * pts.len().ilog2());
            sorted.as_slice()
        } else {
            pts
        };
        let n = pts.len();
        if n < 14 {
            return None;
        }
        let step = (n / 40).max(1);
        let mut best = None;
        let mut score = f64::NEG_INFINITY;
        for i in (0..n).step_by(step) {
            let (y, x) = pts[i];
            for j in (i + n / 6..n).step_by(step) {
                let dy = pts[j].0 - y;
                if dy < 20. {
                    continue;
                }
                let slope = (pts[j].1 - x) / dy;
                if slope.abs() > 0.6 {
                    continue;
                }
                let base = x - slope * (y - 450.);
                let rows = pts
                    .iter()
                    .filter(|&&(y, x)| (x - (base + slope * (y - 450.))).abs() <= 7.)
                    .count();
                let dist = (base - 640.).abs();
                let value = rows as f64 - dist / 20. + if dist <= 100. { 1000. } else { 0. };
                if rows >= 14 && value > score {
                    score = value;
                    best = Some(Self { base, slope, rows });
                }
            }
        }
        let Some(mut leg) = best else {
            let mut xs: Vec<_> = pts.iter().map(|&(_, x)| x).collect();
            xs.sort_unstable_by(f64::total_cmp);
            let base = (xs[n / 2] + xs[(n - 1) / 2]) * 0.5;
            let rows = xs.iter().filter(|&&x| (x - base).abs() <= 7.).count();
            return (rows >= 14).then_some(Self {
                base,
                slope: 0.,
                rows,
            });
        };
        for _ in 0..2 {
            let (mut sx, mut sy, mut yy, mut xy, mut count) = (0., 0., 0., 0., 0.);
            let mut span = None;
            for &(y, x) in pts {
                if (x - leg.x(y)).abs() > 7. {
                    continue;
                }
                let (_, last) = span.get_or_insert((y, y));
                *last = y;
                let y = y - 450.;
                sx += x;
                sy += y;
                xy += x * y;
                yy += y * y;
                count += 1.;
            }
            if count < 14. || span.is_none_or(|(a, b)| b - a < 10.) {
                break;
            }
            leg.slope = (xy * count - sx * sy) / (yy * count - sy * sy);
            leg.base = (sx - leg.slope * sy) / count;
        }
        leg.rows = pts
            .iter()
            .filter(|&&(y, x)| (x - leg.x(y)).abs() <= 7.)
            .count();
        Some(leg)
    }
    fn skew(self) -> f64 {
        let a = 4. * (1f64 / 0.75).atan2(self.slope);
        a.sin().atan2(a.cos()).to_degrees() * 0.25
    }
    fn seen(self, m: &[u8], y: usize) -> bool {
        let cx = self.x(y as f64);
        let a = (cx - 14.).ceil() as usize;
        let b = ((cx + 14.).floor() as usize + 1).min(W);
        a < b && m[y * W + a..y * W + b].contains(&255)
    }
    fn extent(self, m: &[u8], dir: i32) -> (i32, i32) {
        let (mut last, mut gap, mut start) = (0, 0, 0);
        for d in 1..=if dir < 0 { 358 } else { 269 } {
            let y = (450 + dir * d) as usize;
            if (306..459).contains(&y) && (601.0..=685.).contains(&self.x(y as f64)) {
                continue;
            }
            if self.seen(m, y) {
                if last == 0 {
                    start = gap;
                }
                last = d;
                gap = 0;
            } else {
                gap += 1;
                if gap > if last > 0 { 30 } else { 110 } {
                    break;
                }
            }
        }
        (last, start)
    }
    fn resume(self, m: &[u8], ahead: i32) -> Option<i32> {
        let mut hits = 0;
        for y in (93..if ahead > 0 { 450 - ahead } else { 306 }).rev() {
            let cx = self.x(y as f64);
            let mut hit = false;
            runs(
                &m[y as usize * W..],
                (cx - 60.) as usize,
                ((cx + 60.) as usize).min(W),
                |a, b| {
                    hit |= b - a <= 46 && cx >= a as f64 - 14. && cx <= b as f64 + 13.;
                },
            );
            hits = if hit { hits + 1 } else { 0 };
            if hits >= 8 {
                let found = 450 - y - 7;
                return (found > ahead + 30).then_some(found);
            }
        }
        None
    }
    fn branches(self, m: &[u8]) -> Vec<Branch> {
        let mut rows = [Vec::new(), Vec::new()];
        for y in 93..H {
            let cx = self.x(y as f64);
            runs(&m[y * W..], 0, W, |a, b| {
                let sprite =
                    (306..459).contains(&y) && (b.abs_diff(607) <= 16 || a.abs_diff(679) <= 16);
                let wide = b - a > 46;
                if !wide && !(sprite && b - a > 28)
                    || !sprite && (cx < a as f64 - 16. || cx > b as f64 + 15.)
                {
                    return;
                }
                for (idx, d) in [cx - a as f64, b as f64 - 1. - cx].into_iter().enumerate() {
                    if d >= 40. {
                        rows[idx].push((y, d.round_ties_even() as i32, wide));
                    }
                }
            });
        }
        let mut result = Vec::new();
        for idx in [1, 0] {
            for band in rows[idx].chunk_by(|a, b| b.0 - a.0 <= 4) {
                if band.len() < 4 {
                    continue;
                }
                let side = if idx == 1 { 1 } else { -1 };
                let reach = band.iter().map(|v| v.1).max().unwrap();
                let y = band.iter().map(|v| v.0).sum::<usize>() as f64 / band.len() as f64;
                let row = y.round_ties_even() as usize;
                let far = self.x(row as f64) + f64::from(side * reach);
                let jog = reach <= 150
                    && (row.saturating_sub(74).max(93)..=row - 22)
                        .filter(|r| {
                            let mut hit = false;
                            runs(&m[r * W..], 0, W, |a, b| {
                                hit |= b - a <= 46 && far >= a as f64 - 22. && far <= b as f64 + 21.
                            });
                            hit
                        })
                        .count()
                        >= 8;
                if jog || band.iter().filter(|v| v.2).count() >= 4 {
                    result.push(Branch {
                        side,
                        dy: y - 450.,
                        reach,
                        jog,
                    });
                }
            }
        }
        result
    }
}

#[derive(Clone, Copy, Debug)]
struct Branch {
    side: i32,
    dy: f64,
    reach: i32,
    jog: bool,
}

#[derive(Default, Debug)]
struct View {
    rail: Option<f64>,
    skew: Option<f64>,
    ahead: i32,
    behind: i32,
    branches: Vec<Branch>,
    end: bool,
    hidden: bool,
    pixels: usize,
    under: bool,
    tiles: Vec<Tile>,
    rows: usize,
    gap: Option<i32>,
    capped: bool,
    resume: Option<i32>,
    ahead_gap: i32,
}
fn visible(line: &mut [u8]) {
    for y in 306..459 {
        for x in 607..679 {
            if player(x, y) {
                line[y * W + x] = 0;
            }
        }
    }
}
impl Scene {
    fn observe(&self, mut line: Vec<u8>, tiles: bool, ai: Option<Vec<u8>>) -> View {
        let pixels = line.iter().filter(|&&p| p != 0).count();
        let mut view = View {
            pixels,
            capped: true,
            ..View::default()
        };
        if pixels == 0 {
            return view;
        }
        let night = self.night(&line);
        visible(&mut line);
        let mut points = Vec::new();
        for y in 90..610 {
            runs(&line[y * W..], 470, 810, |a, b| {
                if (3..=46).contains(&(b - a)) {
                    points.push((y as f64, (a + b - 1) as f64 * 0.5))
                }
            });
        }
        let mut fit = Leg::fit(&points);
        if let Some(leg) = fit.filter(|leg| (leg.base - 640.).abs() >= 40.) {
            for br in Leg::CENTER.branches(&line) {
                let y = br.dy + 450.;
                if f64::from(br.side) * (leg.base - 640.) <= 0.
                    || br.reach > 150
                    || ((leg.x(y) - 640.).abs() - f64::from(br.reach)).abs() > 22.
                {
                    continue;
                }
                if points
                    .iter()
                    .filter(|&&(r, x)| r > y + 22. && (x - leg.x(r)).abs() <= 7.)
                    .count()
                    < 7
                {
                    let below = points.partition_point(|&(r, _)| r <= y.round_ties_even() + 22.);
                    if let Some(own) = Leg::fit(&points[below..])
                        .filter(|v| (v.base - 640.).abs() < (leg.base - 640.).abs())
                    {
                        fit = Some(own);
                    }
                    break;
                }
            }
        }
        let leg = fit.unwrap_or(Leg::CENTER);
        if tiles {
            view.tiles = self.tiles(leg, night, ai);
        }
        view.branches = leg.branches(&line);
        if fit.is_none() {
            view.resume = leg.resume(&line, 0);
            view.hidden = view.resume.is_some();
            return view;
        }
        view.rail = Some(leg.base);
        view.skew = Some(leg.skew());
        view.rows = leg.rows;
        (view.ahead, view.ahead_gap) = leg.extent(&line, -1);
        view.behind = leg.extent(&line, 1).0;
        view.gap = (459..720)
            .find(|&y| leg.seen(&line, y))
            .map(|y| y as i32 - 450);
        view.under = view.gap.is_some_and(|d| d < 31);
        let cap = |y: i32, from: f64, to: f64, open: bool| {
            let x = leg.x(y as f64);
            let mut n = 0;
            let mut soil = 0;
            for r in (y as f64 - from) as usize..(y as f64 - to) as usize {
                for c in (x - 30.) as usize..((x + 30.) as usize).min(W) {
                    if !open || !player(c, r) {
                        n += 1;
                        soil += i32::from(self.soil[r * W + c] != 0);
                    }
                }
            }
            (n >= 60).then(|| f64::from(soil) / f64::from(n))
        };
        view.capped = view
            .gap
            .and_then(|d| cap(d + 450, 30., 4., true))
            .is_none_or(|v| v >= 0.45);
        view.resume = leg.resume(&line, view.ahead);
        if view.resume.is_none() && view.ahead < 150 {
            let mut loose = clean(self.loose.clone());
            visible(&mut loose);
            view.resume = leg.resume(&loose, view.ahead);
        }
        let top = 450 - view.ahead;
        if view.ahead > 0
            && top > 122
            && !view
                .branches
                .iter()
                .any(|b| (b.dy + view.ahead as f64).abs() <= 37.5)
        {
            view.end = cap(top, 30., 6., false).unwrap_or(0.) >= 0.45
                && cap(top, 82.5, 45., false).unwrap_or(0.) <= 0.15
                && view.resume.is_none();
            view.hidden = !view.end;
        } else if view.ahead == 0 {
            view.hidden = view.resume.is_some();
        }
        view
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_line() {
    let path = std::env::var_os("TREE_ORACLE")
        .expect("set TREE_ORACLE to the blind JSON trace in the replay directory");
    let dir = std::path::Path::new(&path).parent().unwrap();
    let cases: Vec<(f64, serde_json::Value)> =
        serde_json::from_slice(&std::fs::read(dir.join("lines.json")).unwrap()).unwrap();
    let (sun, _) = super::light::Sun::parse(&serde_json::json!({}));
    for (i, (hour, want)) in cases.into_iter().enumerate() {
        let path = if i < 4 {
            format!("frame{}.bgr", i + 1)
        } else {
            format!("road{i}.bgr")
        };
        let img = std::fs::read(dir.join(path)).unwrap();
        let scene = Scene::segment(&img, sun.at(hour));
        for (name, m) in [("cv", &scene.line), ("dirt", &scene.soil)] {
            let expected = std::fs::read(dir.join(format!("{name}{i}.mask"))).unwrap();
            let diff = m.iter().zip(expected).filter(|(a, b)| **a != *b).count();
            assert_eq!(diff, 0, "frame {i} {name}");
        }
        let view = scene.observe(scene.line.clone(), true, None);
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "case {i}, {a} != {b}");
        near(
            view.rail.unwrap_or(-1.),
            want["rail_x"].as_f64().unwrap_or(-1.),
        );
        near(
            view.skew.unwrap_or(-1.),
            want["skew_deg"].as_f64().unwrap_or(-1.),
        );
        assert_eq!(view.ahead as f64, want["ahead_px"].as_f64().unwrap());
        assert_eq!(view.behind as f64, want["behind_px"].as_f64().unwrap());
        assert_eq!(
            view.ahead_gap as f64,
            want["ahead_gap_px"].as_f64().unwrap()
        );
        assert_eq!(view.end, want["end_ahead"].as_bool().unwrap());
        assert_eq!(view.hidden, want["hidden_ahead"].as_bool().unwrap());
        assert_eq!(view.under, want["under_feet"].as_bool().unwrap());
        assert_eq!(view.capped, want["behind_capped"].as_bool().unwrap());
        assert_eq!(view.resume.map(f64::from), want["resume_ahead_px"].as_f64());
        assert_eq!(view.rows, want["leg_rows"].as_u64().unwrap() as usize);
        let branches = want["branches"].as_array().unwrap();
        assert_eq!(view.branches.len(), branches.len(), "case {i}");
        for (b, v) in view.branches.iter().zip(branches) {
            near(b.dy, v["dy"].as_f64().unwrap());
            assert_eq!(v["reach_px"], b.reach);
            assert_eq!(v["jog"], b.jog);
        }
        let tiles = want["tiles"].as_array().unwrap();
        assert_eq!(view.tiles.len(), tiles.len(), "case {i}");
        for (t, v) in view.tiles.iter().zip(tiles) {
            near(t.dx, v["dx"].as_f64().unwrap());
            near(t.dy, v["dy"].as_f64().unwrap());
            assert_eq!(v["area_px"], t.area);
        }
    }
}

mod route;
mod track;

use super::{
    light::Sun,
    model::Model,
    swing::Chop,
    yaw::{self, Yaw},
    Host, Result, Stop,
};

trait Reader<F> {
    fn read(&mut self, f: &F, tiles: bool) -> View;
    fn skew(&mut self, f: &F, turn: bool) -> Option<f64> {
        let _ = turn;
        self.read(f, false).skew
    }
}

struct Vision {
    light: Sun,
    line: Option<Model>,
    tiles: Option<Model>,
}
impl Vision {
    fn scene(&mut self, bgr: &[u8]) -> (Scene, Vec<u8>) {
        let scene = Scene::segment(bgr, self.light.now());
        let line = if let Some(mut net) = self.line.as_mut().and_then(|m| m.white(bgr)) {
            for (v, &p) in net.iter_mut().zip(&scene.line) {
                *v |= p;
            }
            clean(net)
        } else {
            scene.line.clone()
        };
        (scene, line)
    }
}

impl Reader<super::super::vision::Frame<'_>> for Vision {
    fn read(&mut self, f: &super::super::vision::Frame<'_>, tiles: bool) -> View {
        let bgr = f.bgr();
        let (scene, line) = self.scene(bgr);
        let spots = if tiles && line.contains(&255) {
            self.tiles.as_mut().and_then(|m| m.tiles(bgr))
        } else {
            None
        };
        scene.observe(line, tiles, spots)
    }
    fn skew(&mut self, f: &super::super::vision::Frame<'_>, turn: bool) -> Option<f64> {
        let (scene, line) = self.scene(f.bgr());
        let simple = || {
            let v = scene.observe(line.clone(), false, None);
            v.skew.filter(|_| v.rows >= 60)
        };
        let edges = || yaw::edges(&line, &scene.soil);
        if turn {
            edges().or_else(simple)
        } else {
            simple().or_else(edges)
        }
    }
}

fn key(side: i32) -> &'static str {
    if side < 0 {
        "left"
    } else {
        "right"
    }
}

fn settled<H: Host>(
    h: &H,
    reader: &mut impl Reader<H::Frame>,
    tiles: bool,
    polls: u32,
) -> Result<Option<(H::Frame, View)>> {
    let Some(mut f) = h.capture() else {
        return Ok(None);
    };
    let mut v = reader.read(&f, tiles);
    for _ in 1..polls {
        let Some(x) = v.rail else { break };
        h.wait(0.07)?;
        let Some(next) = h.capture() else { break };
        let view = reader.read(&next, tiles);
        let Some(new) = view.rail else { break };
        v = view;
        f = next;
        if (new - x).abs() <= 4. {
            break;
        }
    }
    Ok(Some((f, v)))
}

fn center<H: Host>(
    h: &H,
    reader: &mut impl Reader<H::Frame>,
    tol: f64,
    turn: f64,
) -> Result<(Option<f64>, i32)> {
    let mut read =
        || -> Result<Option<f64>> { Ok(settled(h, reader, false, 2)?.and_then(|(_, v)| v.rail)) };
    let Some(mut rail) = read()? else {
        return Ok((None, 0));
    };
    let mut side = 0;
    for _ in 0..2 {
        let dx = rail - 640.;
        let dir = dx.signum() as i32;
        if dx.abs() <= tol || side == -dir {
            break;
        }
        let duration =
            if side == 0 { turn } else { 0. } + ((dx.abs() - 25.) / 300.).clamp(0.05, 0.25);
        side = dir;
        h.hold(key(side), duration)?;
        h.wait(0.10)?;
        let Some(x) = read()? else { break };
        rail = x;
    }
    Ok((Some(rail), side))
}

impl View {
    fn near(&self, t: Tile, dy: f64, tol: f64) -> Option<Tile> {
        self.tiles
            .iter()
            .copied()
            .filter(|p| t.side == p.side && (p.dy - dy).abs() <= tol)
            .min_by(|a, b| (a.dy - dy).abs().total_cmp(&(b.dy - dy).abs()))
    }
    fn start(&self) -> Option<i32> {
        let on = self.rail.is_some_and(|x| (x - 640.).abs() <= 70.);
        if on && (self.ahead >= 40 || self.resume.is_some()) {
            return Some(0);
        }
        self.here(0)
            .map(|b| b.side)
            .or_else(|| (on && self.behind >= 40).then_some(2))
    }
    fn here(&self, skip: i32) -> Option<Branch> {
        self.branches
            .iter()
            .rev()
            .copied()
            .filter(|b| b.side != skip && b.dy.abs() <= 40.)
            .max_by_key(|b| b.reach)
    }
}

fn station<H: Host>(
    h: &H,
    reader: &mut impl Reader<H::Frame>,
    mut f: H::Frame,
    mut tile: Tile,
    mut facing: i32,
    refresh: bool,
    speed: f64,
    chop: &Chop,
    eaten: &mut u32,
) -> Result<(Tile, Result)> {
    if refresh {
        h.wait(0.08)?;
        if let Some((next, v)) = settled(h, reader, true, 2)? {
            if let Some(t) = v.near(tile, tile.dy, 60.) {
                tile = t;
                f = next;
            }
        }
    }
    for _ in 0..3 {
        if (-20.0..=30.).contains(&tile.dy) {
            break;
        }
        facing = 0;
        let expected = if tile.dy < 0. {
            let duration = (0.08 + (tile.dy.abs() - 33.).max(0.) / speed).clamp(0.08, 0.22);
            h.hold("forward", duration)?;
            tile.dy + 33. + speed * (duration - 0.08)
        } else {
            let duration = (0.135 + (tile.dy - 6.) / speed).clamp(0.14, 0.45);
            h.hold("backward", duration)?;
            tile.dy - speed * (duration - 0.135)
        };
        h.wait(0.05)?;
        let Some((next, v)) = settled(h, reader, true, 3)? else {
            break;
        };
        f = next;
        let Some(t) = v.near(tile, expected, 60.) else {
            break;
        };
        tile = t;
    }
    let turn = if facing == -tile.side { 0.10 } else { 0. };
    let dur = (turn + (tile.dx.abs() - 25.).max(0.) / 300. + 0.04).clamp(0.12, 0.70);
    let face = key(tile.side);
    h.hold(face, dur)?;
    let offset = |v: View| v.rail.map(|x| (640. - x) * f64::from(tile.side));
    let mut off = None;
    for attempt in 0..2 {
        h.wait(0.12)?;
        let Some(next) = h.capture() else { break };
        f = next;
        off = offset(reader.read(&f, false));
        let Some(px) = off else { break };
        if px >= 46. || attempt == 1 {
            break;
        }
        h.hold(face, ((63. - px) / 300. + 0.06).clamp(0.06, 0.25))?;
    }
    h.log(&format!(
        "进站 {face}，砖 dx {:+.0} dy {:+.0}，范围 {}–{}，横移 {dur:.2}s。",
        tile.dx, tile.dy, tile.left, tile.right
    ));
    let mut empty = |img: &H::Frame| {
        off.is_some_and(|before| {
            before >= 46.
                && offset(reader.read(img, false))
                    .is_some_and(|after| after >= 85. && after - before >= 20.)
        })
    };
    let outcome = Chop {
        face,
        facing: true,
        ..*chop
    }
    .execute(h, f, eaten, Some(&mut empty))
    .map(drop);
    Ok((tile, outcome))
}

pub(super) use route::Plan;
pub(super) fn grid_skew(bgr: &[u8], sun: Sun) -> Option<f64> {
    [0., 16.5, 12.].into_iter().find_map(|hour| {
        let scene = Scene::segment(bgr, sun.at(hour));
        yaw::edges(&scene.line, &scene.soil)
    })
}
mod tiles;
pub(super) use tiles::Preset;
