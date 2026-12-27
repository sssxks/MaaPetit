use super::model::Masks;

#[derive(Clone, Copy, Debug)]
struct Tile {
    dx: f64,
    y: f64,
    area: usize,
}
impl Tile {
    fn right(self) -> bool {
        self.dx > 0.
    }
    fn dy(self) -> f64 {
        self.y - 550.
    }
}

#[derive(Debug, Default)]
struct View {
    rail: Option<f64>,
    angle: f64,
    continues: bool,
    branch: Option<(bool, f64, usize)>,
    end: bool,
    tiles: Vec<Tile>,
    line: usize,
    soil: usize,
    bounds: Option<(usize, usize)>,
}

fn median(xs: &mut [f64]) -> f64 {
    xs.sort_unstable_by(f64::total_cmp);
    (xs[xs.len() / 2] + xs[(xs.len() - 1) / 2]) * 0.5
}

fn fit(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    if points.len() < 10 {
        return None;
    }
    let mut x = 0.;
    let mut y = 0.;
    let mut xy = 0.;
    let mut yy = 0.;
    for &(a, b) in points {
        x += a;
        y += b;
        xy += a * b;
        yy += b * b;
    }
    let n = points.len() as f64;
    let slope = (xy * n - x * y) / (yy * n - y * y);
    Some(((x - slope * y) / n, slope))
}

fn rail(line: &[u8]) -> (Option<f64>, f64) {
    let mut pts = Vec::with_capacity(134);
    let mut xs = Vec::with_capacity(420);
    for y in 582..716 {
        xs.clear();
        for x in 430..850 {
            if line[y * 1280 + x] != 0 {
                xs.push(x as f64)
            }
        }
        if xs.len() >= 4 && xs[xs.len() - 1] - xs[0] < 120. {
            pts.push((median(&mut xs), y as f64 - 560.));
        }
    }
    let Some((base, slope)) = fit(&pts) else {
        xs.clear();
        for y in 582..720 {
            for x in 530..750 {
                if line[y * 1280 + x] != 0 {
                    xs.push(x as f64)
                }
            }
        }
        return ((xs.len() >= 80).then(|| median(&mut xs)), 0.);
    };
    pts.retain(|&(x, y)| (x - (base + y * slope)).abs() <= 14.);
    let (base, slope) = fit(&pts).unwrap_or((base, slope));
    (Some(base), slope.atan().to_degrees())
}

fn branch(line: &[u8]) -> Option<(bool, f64, usize)> {
    let mut left = 1280;
    let mut right = 0;
    let mut counts = [[0usize; 200]; 2];
    for y in 520..720 {
        for x in 0..1280 {
            if line[y * 1280 + x] == 0 {
                continue;
            }
            left = left.min(x);
            right = right.max(x);
            if x < 540 || x >= 740 {
                counts[usize::from(x >= 740)][y - 520] += 1;
            }
        }
    }
    if right < left + 180 {
        return None;
    }
    let [l, r] = counts.map(|c| c.iter().sum::<usize>());
    let side = usize::from(r > l);
    let n = l.max(r);
    if n < 1100 || n < 2 * l.min(r) {
        return None;
    }
    let row = |mut k: usize| {
        for (i, &count) in counts[side].iter().enumerate() {
            if k < count {
                return (520 + i) as f64;
            }
            k -= count;
        }
        unreachable!()
    };
    Some((side == 1, (row(n / 2) + row((n - 1) / 2)) * 0.5, n))
}

// Binary 19x5 closing. Sweeping two axes avoids scanning 95 neighbours per pixel.
fn close(mut mask: Vec<u8>) -> Vec<u8> {
    let mut tmp = vec![0; mask.len()];
    for dilate in [true, false] {
        for (src, dst) in mask.chunks_exact(1280).zip(tmp.chunks_exact_mut(1280)) {
            if !src.iter().any(|&v| v != 0) {
                dst.fill(0);
                continue;
            }
            let mut n = 0i32;
            for x in 0..1289 {
                if x < 1280 {
                    n += i32::from((src[x] != 0) == dilate)
                }
                if x >= 19 {
                    n -= i32::from((src[x - 19] != 0) == dilate)
                }
                if x >= 9 {
                    dst[x - 9] = u8::from((n > 0) == dilate);
                }
            }
        }
        for y in 0usize..720 {
            let row = &mut mask[y * 1280..(y + 1) * 1280];
            row.copy_from_slice(&tmp[y * 1280..(y + 1) * 1280]);
            for r in y.saturating_sub(2)..=(y + 2).min(719) {
                if r == y {
                    continue;
                }
                for (a, &b) in row.iter_mut().zip(&tmp[r * 1280..(r + 1) * 1280]) {
                    *a = if dilate { *a | b } else { *a & b };
                }
            }
        }
    }
    mask
}

fn tiles(mask: Vec<u8>, center: f64) -> Vec<Tile> {
    let mut samples = Vec::new();
    if !mask.iter().any(|&v| v != 0) {
        return samples;
    }
    let mut mask = close(mask);
    let mut stack = Vec::new();
    for i in 0..mask.len() {
        if mask[i] == 0 {
            continue;
        }
        mask[i] = 0;
        stack.push(i);
        let (mut sx, mut sy, mut area) = (0usize, 0usize, 0usize);
        while let Some(k) = stack.pop() {
            let (x, y) = (k % 1280, k / 1280);
            sx += x;
            sy += y;
            area += 1;
            for r in y.saturating_sub(1)..=(y + 1).min(719) {
                for c in x.saturating_sub(1)..=(x + 1).min(1279) {
                    let j = r * 1280 + c;
                    if mask[j] != 0 {
                        mask[j] = 0;
                        stack.push(j);
                    }
                }
            }
        }
        let dx = sx as f64 / area as f64 - center;
        let y = sy as f64 / area as f64;
        if (420..=26000).contains(&area) && y >= 450. && (75.0..=420.0).contains(&dx.abs()) {
            samples.push(Tile { dx, y, area });
        }
    }
    samples.sort_by(|a, b| {
        a.right()
            .cmp(&b.right())
            .then(a.y.total_cmp(&b.y))
            .then(a.dx.total_cmp(&b.dx))
    });
    let mut groups: Vec<(Tile, Vec<f64>)> = Vec::new();
    for tile in samples {
        if let Some((group, xs)) = groups.iter_mut().find(|(g, xs)| {
            g.right() == tile.right()
                && (g.y - tile.y).abs() <= 36.
                && xs.iter().any(|x| (x - tile.dx).abs() <= 140.)
        }) {
            let total = group.area + tile.area;
            let avg =
                |a: f64, b: f64| (a * group.area as f64 + b * tile.area as f64) / total as f64;
            *group = Tile {
                dx: avg(group.dx, tile.dx),
                y: avg(group.y, tile.y),
                area: total,
            };
            xs.push(tile.dx);
        } else {
            groups.push((tile, vec![tile.dx]))
        }
    }
    let mut tiles: Vec<_> = groups.into_iter().map(|(tile, _)| tile).collect();
    tiles.sort_by(|a, b| {
        a.dy()
            .abs()
            .total_cmp(&b.dy().abs())
            .then(a.dx.abs().total_cmp(&b.dx.abs()))
    });
    tiles
}

impl View {
    fn has_line(&self) -> bool {
        self.rail.is_some() || self.branch.is_some() || self.line >= 120
    }
    fn analyze(Masks { line, soil, chop }: Masks) -> Self {
        let (rail, angle) = rail(&line);
        let branch = branch(&line);
        let count = |p: &[u8]| p.iter().filter(|&&v| v != 0).count();
        let bottom = |p: &[u8], w: usize| {
            (678..720)
                .map(|y| count(&p[y * 1280 + 640 - w..y * 1280 + 640 + w]))
                .sum::<usize>()
        };
        let continues = bottom(&line, 210) >= 140;
        let bounds = line
            .iter()
            .position(|&p| p != 0)
            .zip(line.iter().rposition(|&p| p != 0))
            .map(|(a, b)| (a / 1280, b / 1280));
        let pixels = count(&line);
        let end = pixels >= 140
            && !continues
            && branch.is_none()
            && bottom(&soil, 140) < 180
            && bounds.is_some_and(|(_, y)| y < 692);
        Self {
            rail,
            angle,
            branch,
            continues,
            bounds,
            end,
            tiles: tiles(chop, rail.unwrap_or(640.)),
            line: pixels,
            soil: count(&soil),
        }
    }
}

#[cfg(test)]
#[test]
fn replay_geometry() {
    let Some(path) = std::env::var_os("TREE_ORACLE") else {
        return;
    };
    let path = std::path::Path::new(&path).with_file_name("geometry.json");
    type Case = (Vec<[usize; 5]>, serde_json::Value);
    let cases: Vec<Case> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    for (i, (rects, want)) in cases.into_iter().enumerate() {
        let mut masks: [Vec<u8>; 3] = std::array::from_fn(|_| vec![0; 1280 * 720]);
        for [k, x, y, r, b] in rects {
            for row in y..b {
                masks[k][row * 1280 + x..row * 1280 + r].fill(255)
            }
        }
        let [line, soil, chop] = masks;
        let view = View::analyze(Masks { line, soil, chop });
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-7, "case {i}, {a} != {b}");
        near(
            view.rail.unwrap_or(-1.),
            want["rail_x"].as_f64().unwrap_or(-1.),
        );
        near(view.angle, want["rail_angle_deg"].as_f64().unwrap());
        assert_eq!(view.continues, want["bottom_continues"].as_bool().unwrap());
        assert_eq!(view.end, want["dead_end_likely"].as_bool().unwrap());
        assert_eq!(
            view.branch
                .map(|(r, _, _)| if r { "right" } else { "left" }),
            want["branch_side"].as_str()
        );
        if let Some((_, y, n)) = view.branch {
            near(y, want["branch_y"].as_f64().unwrap());
            assert_eq!(want["branch_px"], n);
        }
        let tiles = want["tiles"].as_array().unwrap();
        assert_eq!(view.tiles.len(), tiles.len(), "case {i}");
        for (t, expected) in view.tiles.iter().zip(tiles) {
            near(t.dx, expected["dx"].as_f64().unwrap());
            near(t.dy(), expected["dy"].as_f64().unwrap());
            assert_eq!(expected["area_px"], t.area);
        }
    }
}

#[test]
fn rail_with_right_corner_and_split_left_tile() {
    let mut line = vec![0; 1280 * 720];
    let mut chop = line.clone();
    for y in 582..650 {
        line[y * 1280 + 636..y * 1280 + 645].fill(255);
    }
    for y in 640..650 {
        line[y * 1280 + 640..y * 1280 + 910].fill(255);
    }
    for y in 530..570 {
        chop[y * 1280 + 420..y * 1280 + 455].fill(255);
        chop[y * 1280 + 485..y * 1280 + 520].fill(255);
    }
    let v = View::analyze(Masks {
        line,
        chop,
        soil: vec![0; 1280 * 720],
    });
    assert_eq!(v.rail, Some(640.));
    assert_eq!(v.branch, Some((true, 644.5, 1700)));
    assert!(!v.end && !v.continues);
    assert_eq!(v.tiles.len(), 1);
    assert_eq!(v.tiles[0].dx, -170.5);
}

use super::{
    swing::{Chop, Swing},
    Host, Result, Stop,
};

fn side(right: bool) -> &'static str {
    if right {
        "right"
    } else {
        "left"
    }
}

impl View {
    fn nearest(&self, right: bool, tol: f64) -> Option<Tile> {
        self.tiles
            .iter()
            .copied()
            .filter(|t| t.right() == right && t.dy().abs() <= tol)
            .min_by(|a, b| a.dy().abs().total_cmp(&b.dy().abs()))
    }
    fn fresh(&self, memory: &mut Vec<Tile>, shift: Option<f64>) -> (Option<Tile>, Option<Tile>) {
        let mut used = vec![false; self.tiles.len()];
        let mut shifts = Vec::new();
        let mut missing = Vec::new();
        memory.retain_mut(|m| {
            let target = m.y - shift.unwrap_or(0.);
            let cost = |t: &Tile| (t.y - target).abs() + 0.35 * (t.dx - m.dx).abs();
            let best = self
                .tiles
                .iter()
                .enumerate()
                .filter(|(i, t)| {
                    !used[*i]
                        && m.right() == t.right()
                        && (t.dx - m.dx).abs() <= 145.
                        && if shift.is_some() {
                            (-135.0..=24.).contains(&(t.y - m.y))
                        } else {
                            (t.y - m.y).abs() <= 52.
                        }
                })
                .min_by(|(_, a), (_, b)| cost(a).total_cmp(&cost(b)));
            if let Some((idx, t)) = best {
                used[idx] = true;
                shifts.push(m.y - t.y);
                *m = *t;
                m.y >= 420.
            } else {
                missing.push(*m);
                false
            }
        });
        let fallback = shift.map_or(0., |s| {
            if shifts.is_empty() {
                s
            } else {
                median(&mut shifts)
            }
            .clamp(24., 115.)
        });
        for mut m in missing {
            m.y -= fallback;
            if m.y >= 420. {
                memory.push(m)
            }
        }
        let mut ready = None;
        let mut approach = None;
        for (&t, seen) in self.tiles.iter().zip(used) {
            if seen
                || memory
                    .iter()
                    .any(|m| m.right() == t.right() && (m.y - t.y).abs() <= 44.)
            {
                continue;
            }
            if (530.0..=574.).contains(&t.y)
                && ready.is_none_or(|p: Tile| t.dy().abs() < p.dy().abs())
            {
                ready = Some(t)
            }
            if t.y > 574. && t.y <= 665. && approach.is_none_or(|p: Tile| t.y < p.y) {
                approach = Some(t)
            }
        }
        (ready, approach)
    }
    fn center(&self, h: &impl Host, tol: f64) -> Result<bool> {
        let offset = self.rail.unwrap_or(640.) - 640.;
        if offset.abs() <= tol {
            return Ok(false);
        }
        h.hold(
            side(offset > 0.),
            (0.09 + offset.abs() / 560.).clamp(0.14, 0.26),
        )?;
        h.wait(0.08)?;
        Ok(true)
    }
    fn trim(&self, h: &impl Host, last: i32) -> Result<i32> {
        if self.rail.is_none_or(|x| (x - 640.).abs() > 60.) || self.angle.abs() <= 5.5 {
            return Ok(0);
        }
        let gain = if self.angle * f64::from(last) > 0. {
            0.5
        } else {
            1.
        };
        let dx = (-self.angle * 3.5 * gain)
            .round_ties_even()
            .clamp(-90., 90.) as i32;
        if dx.abs() < 12 {
            return Ok(0);
        }
        rotate(h, dx, 1)?;
        Ok(dx.signum())
    }
}

fn rotate(h: &impl Host, mut dx: i32, steps: i32) -> Result {
    for n in (1..=steps).rev() {
        let chunk = (f64::from(dx) / f64::from(n)).round_ties_even() as i32;
        h.turn(chunk, 0)?;
        dx -= chunk;
        h.wait(0.06)?;
    }
    h.wait(0.14)
}

pub(super) struct Patrol {
    pub hold: f64,
    pub pickup: Option<f64>,
    pub eat: bool,
    pub on_move: bool,
    pub step: f64,
    pub limit: u32,
    pub budget: u32,
    pub pitch: f64,
}

impl Patrol {
    fn attack(&self, h: &impl Host, face: &'static str, eaten: &mut u32) -> Result {
        let mut left = self.hold;
        let mut retries = 0;
        while left > 0.03 {
            let start = h.now();
            let low = h.pressed("primary_action", || loop {
                h.check()?;
                let rem = left - (h.now() - start);
                if rem <= 0.02 {
                    return Ok(false);
                }
                h.wait(rem.min(0.35))?;
                if left - (h.now() - start) > 0.22 && h.capture().is_some_and(|f| h.low(&f)) {
                    return Ok(true);
                }
            })?;
            let held = h.now() - start;
            if !low {
                break;
            }
            if let Some(f) = h.capture() {
                let (after, n) = h.stamina(f, self.eat, Some(retries))?;
                *eaten += n;
                if !h.axe(&after) {
                    h.equip(Some(&after))?
                }
            }
            retries += 1;
            h.hold(face, 0.08)?;
            h.wait(0.14)?;
            left = self.hold.min((left - held).max(0.) + 0.95);
        }
        h.check()?;
        Chop {
            face,
            facing: true,
            turn: None,
            swing: Swing::Held(self.hold),
            pickup: self.pickup.map(|p| p.max(0.30)),
            wait: 0.25,
            eat: self.eat,
        }
        .collect(h)?;
        Ok(())
    }

    fn station<H: Host>(
        &self,
        h: &H,
        observe: &mut impl FnMut(&H::Frame) -> Option<View>,
        tile: Tile,
        memory: &mut Vec<Tile>,
        eaten: &mut u32,
    ) -> Result {
        let out = side(tile.right());
        let mut current = tile;
        for _ in 0..2 {
            if current.dy().abs() <= 12. {
                break;
            }
            h.hold(
                if current.dy() > 0. {
                    "backward"
                } else {
                    "forward"
                },
                (0.10 + current.dy().abs() / 260.).clamp(0.13, 0.22),
            )?;
            h.wait(0.10)?;
            let Some(fresh) = h
                .capture()
                .as_ref()
                .and_then(&mut *observe)
                .and_then(|v| v.nearest(tile.right(), 75.))
            else {
                break;
            };
            current = fresh;
        }
        h.hold(out, (0.09 + current.dx.abs() / 440.).clamp(0.34, 0.48))?;
        h.wait(0.12)?;
        let mut gap = false;
        if let Some(f) = h.capture() {
            let dist = observe(&f).and_then(|v| v.rail).map(|x| {
                if tile.right() {
                    640. - x
                } else {
                    x - 640.
                }
            });
            gap = dist.is_none_or(|d| d > 245.);
            if dist.is_some_and(|d| d < 95.) {
                h.hold(out, 0.16)?;
                h.wait(0.10)?;
            }
        }
        let outcome = if gap {
            h.log("横移进站未遇到树干阻挡（已偏离白线视野），跳过空挥并立即回正白线。");
            Err(Stop::NoTree)
        } else {
            self.attack(h, out, eaten)
        };
        h.check()?;
        let mut read = || -> Result<Option<View>> {
            h.wait(0.10)?;
            Ok(h.capture().as_ref().and_then(&mut *observe))
        };
        let mut view = read()?;
        if view.as_ref().and_then(|v| v.rail).is_none() {
            h.hold(side(!tile.right()), 0.38)?;
            view = read()?;
        }
        let mut first = None;
        for _ in 0..3 {
            let Some(x) = view.as_ref().and_then(|v| v.rail) else {
                break;
            };
            let right = x > 640.;
            if (x - 640.).abs() <= 52. || first.is_some_and(|r| r != right) {
                break;
            }
            let turn = if first.is_none() { 0.09 } else { 0. };
            first = Some(right);
            h.hold(
                side(right),
                turn + ((x - 640.).abs() / 310.).clamp(0.06, 0.36),
            )?;
            view = read()?;
        }
        if let Some(live) = view.and_then(|v| v.nearest(tile.right(), 85.)) {
            for m in &mut *memory {
                m.y += live.y - tile.y;
            }
            memory.push(live)
        } else {
            memory.push(Tile { y: 550., ..tile })
        }
        outcome
    }
}

#[derive(Default, Debug)]
pub(super) struct Progress {
    pub trees: u32,
    pub steps: u32,
    pub eaten: u32,
    pub corners: u32,
    pub gaps: u32,
    pub lost: u32,
}

impl Patrol {
    fn run<H: Host>(
        &self,
        h: &H,
        mut observe: impl FnMut(&H::Frame) -> Option<View>,
        stats: &mut Progress,
    ) -> Result {
        h.equip(None)?;
        h.walking()?;
        if self.pitch > 0. {
            h.pitch(self.pitch)?
        } else {
            h.log("低俯角归一化俯仰设为 0：保持当前手动视角运行。")
        }
        h.hold("backward", 0.12)?;
        h.wait(0.12)?;
        let start = h.capture().ok_or(Stop::MissingFrame)?;
        let Some(view) = observe(&start).filter(View::has_line) else {
            h.log("未在角色脚下 ROI 区域检测到白线，请站在耕种土路白线上，将镜头调整至白线从脚下向屏幕底边延伸后再启动。");
            return Err(Stop::NoStartLine);
        };
        h.log(&format!("低俯角倒走砍树已启动（pitch_u={:.2}，脚下白线 x={:?}，y范围={:?}，白线像素={}，土路像素={}，长按砍树 {:.1}s）。",self.pitch,view.rail,view.bounds,view.line,view.soil,self.hold));
        if view.trim(h, 0)? != 0 {
            if let Some(v) = h.capture().as_ref().and_then(&mut observe) {
                v.center(h, 56.)?;
            }
        } else {
            view.center(h, 56.)?;
        }
        let mut memory = Vec::new();
        let mut pending = None;
        let mut last_tree = 0;
        let (mut lost, mut end, mut trims, mut last_yaw, mut centered) = (0, 0, 0, 0, false);
        while stats.steps - last_tree < self.budget {
            h.check()?;
            let f = h.capture().ok_or(Stop::MissingFrame)?;
            let (f, n) = h.stamina(f, self.eat, None)?;
            stats.eaten += n;
            let Some(view) = observe(&f).filter(View::has_line) else {
                lost += 1;
                stats.lost = stats.lost.max(lost);
                if lost <= 2 {
                    h.log(&format!(
                        "脚下白线暂时被前景遮挡（第 {lost} 次），小步倒走越过遮挡。"
                    ));
                    h.hold("backward", self.step.max(0.14))?;
                    stats.steps += 1;
                    pending = Some(62.);
                    h.wait(0.10)?;
                } else if lost >= 4 {
                    h.log("连续 4 帧未在脚下 ROI 检测到白线，低俯角倒走砍树安全停止。");
                    return Err(Stop::LineLost);
                } else {
                    h.wait(0.12)?;
                }
                continue;
            };
            lost = 0;
            if self.on_move && pending.is_some() && n == 0 {
                h.pickup_walking(&f)?;
            }
            let (ready, approach) = view.fresh(&mut memory, pending.take());
            if !centered && view.center(h, 68.)? {
                centered = true;
                continue;
            }
            if let Some(tile) = ready {
                let dir = if tile.right() { "右侧 D" } else { "左侧 A" };
                h.log(&format!(
                    "低俯角命中{dir}砍树点（dx={:+.0}, cy={:.0}），进站砍树。",
                    tile.dx, tile.y
                ));
                (trims, last_yaw, centered) = (0, 0, false);
                match self.station(h, &mut observe, tile, &mut memory, &mut stats.eaten) {
                    Err(Stop::NoTree) => {
                        stats.gaps += 1;
                        continue;
                    }
                    outcome => outcome?,
                }
                stats.trees += 1;
                h.count(stats.trees, "points");
                last_tree = stats.steps;
                h.log(&format!(
                    "已完成第 {} 处砍树点（低俯角{dir} 进站长按砍树）。",
                    stats.trees
                ));
                if self.limit > 0 && stats.trees >= self.limit {
                    h.log(&format!(
                        "已达到设定砍树上限（{} 处），自动砍树完成。",
                        stats.trees
                    ));
                    return Ok(());
                }
                continue;
            }
            if let Some((right, y, pixels)) = view.branch.filter(|_| !view.continues) {
                h.log(&format!("脚下检测到向{}拐弯（branch_px={pixels}, y={y}），倒走视角旋转 90° 对齐新路段。",if right{"右侧"}else{"左侧"}));
                if y > 635. {
                    h.hold("backward", 0.16)?;
                    h.wait(0.08)?;
                }
                rotate(h, if right { -1360 } else { 1360 }, 6)?;
                stats.corners += 1;
                memory.clear();
                (end, trims, last_yaw, centered) = (0, 0, 0, false);
                if let Some(post) = h.capture().as_ref().and_then(&mut observe) {
                    post.trim(h, 0)?;
                    post.center(h, 56.)?;
                }
                continue;
            }
            if view.end {
                end += 1;
                if end >= 2 {
                    h.log(&format!(
                        "已倒走至白线路线终点，自动砍树完成（共完成 {} 处砍树点）。",
                        stats.trees
                    ));
                    return Ok(());
                }
                h.wait(0.14)?;
                continue;
            }
            end = 0;
            if !centered && view.center(h, 56.)? {
                centered = true;
                continue;
            }
            if trims < 2 {
                let sign = view.trim(h, last_yaw)?;
                if sign != 0 {
                    last_yaw = sign;
                    trims += 1;
                    continue;
                }
            }
            (trims, last_yaw, centered) = (0, 0, false);
            let base = self.step.max(0.12);
            let duration =
                approach.map_or(base, |tile| (0.05 + tile.dy() / 320.).clamp(0.09, base));
            h.hold("backward", duration)?;
            stats.steps += 1;
            pending = Some(62. * (duration / base));
            h.wait(0.08)?;
        }
        h.log(&format!("连续 {} 步没有砍到树，自动砍树停止（共完成 {} 处砍树点）。请检查角色是否走偏了路线，或路线是否首尾相连成环。",self.budget,stats.trees));
        Err(Stop::Budget)
    }
}

#[cfg(test)]
#[test]
fn replay_patrol() {
    use super::tests::Replay;
    let Some(path) = std::env::var_os("TREE_ORACLE") else {
        return;
    };
    let path = std::path::Path::new(&path).with_file_name("low.json");
    type Case = (
        String,
        u32,
        u32,
        u32,
        bool,
        u32,
        u32,
        u32,
        Vec<serde_json::Value>,
    );
    let cases: Vec<Case> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let plan = Patrol {
        hold: 3.5,
        pickup: Some(1.),
        eat: true,
        on_move: false,
        step: 0.22,
        limit: 0,
        budget: 10,
        pitch: 0.,
    };
    for (case, low, vitality, prompt, ok, trees, steps, eaten, events) in cases {
        let h = Replay {
            low,
            vitality,
            prompt,
            ..Replay::default()
        };
        let mut words = case.split_whitespace();
        let mut stats = Progress::default();
        let outcome = plan.run(
            &h,
            |_| {
                let c = words.next().unwrap_or("end");
                if c == "lost" {
                    return None;
                }
                let mut v = View {
                    rail: match c {
                        "gap" => None,
                        "inL" => Some(780.),
                        "inR" => Some(500.),
                        "off" => Some(730.),
                        "near" => Some(590.),
                        _ => Some(640.),
                    },
                    line: 200,
                    end: c == "end",
                    continues: !matches!(c, "L" | "R" | "end"),
                    angle: match c {
                        "yaw" => 12.,
                        "neg" => -12.,
                        _ => 0.,
                    },
                    ..View::default()
                };
                if matches!(c, "L" | "R") {
                    v.branch = Some((c == "R", 640., 2000))
                }
                if matches!(c, "left" | "right" | "approach" | "behind") {
                    v.tiles.push(Tile {
                        dx: if c == "left" { -160. } else { 160. },
                        y: match c {
                            "approach" => 590.,
                            "behind" => 532.,
                            _ => 550.,
                        },
                        area: 2000,
                    });
                }
                Some(v)
            },
            &mut stats,
        );
        assert_eq!(
            (
                matches!(outcome, Ok(()) | Err(Stop::Vitality)),
                stats.trees,
                stats.steps,
                stats.eaten
            ),
            (ok, trees, steps, eaten),
            "{case}"
        );
        assert_eq!(h.events.into_inner(), events, "{case}");
    }
}
