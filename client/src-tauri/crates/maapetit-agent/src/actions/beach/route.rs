use super::{
    super::cv::Cv,
    lane::{self, part, valid},
    sand::{area, border, connected, grid, infer, opened, shrink, square, SIZE},
    shore::expand,
    Detection,
};
#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) enum Mode {
    Sand,
    Dry,
    Deep,
    Drift,
}
#[derive(Debug)]
pub(super) struct Plan {
    pub side: i8,
    pub mode: Mode,
    pub bearing: f64,
    pub clear: bool,
    pub shallow: bool,
    pub wall: bool,
    pub camera: Option<f64>,
    pub strafe: i8,
}
impl Plan {
    pub fn dry(&self) -> bool {
        matches!(self.mode, Mode::Sand | Mode::Dry)
    }
}
fn center(dry: &[u8], water: &[u8], t: usize, b: usize, right: bool) -> Option<f64> {
    let col = |m: &[u8], x| part(m, [x, t, x + 1, b], |v| v != 0);
    let mut x = 0;
    let mut best: Option<f64> = None;
    while x < 320 {
        if col(dry, x) < 0.42 {
            x += 1;
            continue;
        }
        let l = x;
        while x < 320 && col(dry, x) >= 0.42 {
            x += 1
        }
        let wet = if right {
            x..(x + 24).min(320)
        } else {
            l.saturating_sub(24)..l
        };
        if x - l < 10 || wet.filter(|&i| col(water, i) >= 0.22).count() < 5 {
            continue;
        }
        let offset = ((x - l) as f64 * 0.5).min(18.);
        let target = if right {
            x as f64 - offset
        } else {
            l as f64 + offset
        };
        if best.is_none_or(|old| (target - 160.).abs() < (old - 160.).abs()) {
            best = Some(target)
        }
    }
    best
}
fn grad(d: &[f32], i: usize) -> (f64, f64) {
    let x = |j: usize| d[j + 1] - d[j - 1];
    let y = |j: usize| d[j + 320] - d[j - 320];
    (
        (x(i - 320) + 2. * x(i) + x(i + 320)) as f64,
        (y(i - 1) + 2. * y(i) + y(i + 1)) as f64,
    )
}
struct Contour<'a> {
    cv: &'a Cv,
    side: i8,
    blocked: &'a [u8],
    water: &'a [u8],
    distance: &'a [f32],
}
impl Contour<'_> {
    fn follow(&self, sand: Option<&[u8]>, offset: f32) -> Option<f64> {
        let is_sand = sand.is_some();
        let inward = sand.and_then(|s| self.cv.distance(s, 320));
        let d = inward.as_deref().unwrap_or(self.distance);
        let mut safe = grid(|i| valid(i) && self.blocked[i] == 0 && d[i] >= offset);
        if is_sand && !self.distance.is_empty() {
            let inset = grid(|i| safe[i] != 0 && self.distance[i] >= 7.);
            if area(&inset) >= 120 {
                safe = inset
            }
        }
        let near = is_sand.then(|| expand(self.water, 320, (offset as usize + 20).max(24), 1));
        let edge = |&[x, y]: &[i32; 2]| {
            let i = (320 * y + x) as usize;
            (3..=316).contains(&x)
                && (58..=182).contains(&y)
                && (offset - 1.0..=offset + 4.5).contains(&d[i])
                && near.as_ref().is_none_or(|w| w[i] != 0)
        };
        let mut best = None;
        for mut chain in self.cv.contours(&safe, 320)? {
            if chain.len() < 12 {
                continue;
            }
            for seg in chain.split_mut(|p| !edge(p)).filter(|s| s.len() >= 10) {
                let n = seg.len();
                let step = (n / 4).clamp(2, 6);
                let (mut votes, mut hits, mut samples) = (0., 0, 0);
                for k in (0..n).step_by((n / 10).max(1)) {
                    let [x, y] = seg[k];
                    let a = seg[k.saturating_sub(step)];
                    let b = seg[(k + step).min(n - 1)];
                    let (gx, gy) = grad(d, (320 * y + x) as usize);
                    votes +=
                        ((b[1] - a[1]) as f64 * gx - (b[0] - a[0]) as f64 * gy) * self.side as f64;
                    let norm = gx.hypot(gy);
                    if is_sand && norm > 1e-3 {
                        for p in [6., 16., 28., 40.] {
                            let u = (x as f64 - gx / norm * p).round_ties_even().clamp(0., 319.)
                                as usize;
                            let v = (y as f64 - gy / norm * p).round_ties_even().clamp(0., 191.)
                                as usize;
                            samples += 1;
                            hits += i32::from(self.water[v * 320 + u] != 0)
                        }
                    }
                }
                if samples >= 6 && hits * 4 < samples {
                    continue;
                }
                if votes < 0. {
                    seg.reverse()
                }
                let (sq, mut j) = seg
                    .iter()
                    .enumerate()
                    .map(|(i, [x, y])| ((x - 160).pow(2) + (y - 142).pow(2), i))
                    .min()?;
                let mut acc = 0.;
                while j + 1 < n && acc < 52. {
                    let [x, y] = seg[j];
                    j += 1;
                    acc += ((seg[j][0] - x) as f64).hypot((seg[j][1] - y) as f64);
                }
                let [x, y] = seg[j];
                if acc < 8. || is_sand && y >= 140 && (x - 160).abs() > 35 {
                    continue;
                }
                let fwd = if y < 154 { (142 - y).max(8) } else { 142 - y };
                let bearing = ((x - 160) as f64).atan2(fwd as f64).to_degrees();
                let score = n as f64 * 0.4 - (sq as f32).sqrt() as f64;
                if best.is_none_or(|(s, _)| score > s) {
                    best = Some((score, bearing))
                }
            }
        }
        best.map(|(_, b)| b)
    }
}
pub(super) fn plan(
    cv: &Cv,
    m: &[u8],
    side: i8,
    reefs: &[Detection],
    pier: Option<&[u8]>,
    sea: &[u8],
    pier_ahead: bool,
) -> Option<Plan> {
    if lane::seagrass(m) {
        return None;
    }
    let locked = side != 0;
    let side = if locked { side } else { infer(m, sea, false) };
    if side == 0 {
        return None;
    }
    let mut sand = square(&square(&border(m, 3, 420), 7, false), 7, true);
    let mut deep = border(m, 1, 420);
    let mut shoal = grid(|i| valid(i) && m[i] == 2 && sea[i] == 0);
    let mut blocked = shrink(cv, pier);
    for i in 0..SIZE {
        if sea[i] != 0 {
            deep[i] = 1
        }
        if !valid(i) {
            blocked[i] = 0
        }
        if sea[i] != 0 || blocked[i] != 0 {
            sand[i] = 0
        }
        blocked[i] |= deep[i];
    }
    let nd = area(&deep);
    if nd >= 180 {
        shoal = connected(shoal, &square(&deep, 12, false))
    }
    for hit in reefs {
        let [l, t, r, b] = hit.rect;
        let x = |v: f64| (v * 0.25).round_ties_even() as usize;
        let y = |v: f64| (v * 192. / 720.).round_ties_even() as usize;
        let a = x(l).saturating_sub(3);
        let z = (x(r) + 3).min(320);
        if a < z {
            for row in y(b - (b - t) * 0.45).saturating_sub(2)..(y(b) + 2).min(192) {
                blocked[row * 320 + a..row * 320 + z].fill(1)
            }
        }
    }
    let shallow = part(&shoal, [128, 130, 192, 158], |v| v != 0) >= 0.25;
    let ns = area(&sand);
    let nw = area(&shoal);
    let wall = pier_ahead
        || pier.is_none() && shallow && {
            let other = opened(&grid(|i| m[i] == 0 && valid(i)));
            [96, 186]
                .into_iter()
                .all(|x| part(&other, [x, 74, x + 38, 112], |v| v != 0) >= 0.65)
        };
    let front = wall || part(&blocked, [138, 96, 182, 136], |v| v != 0) >= 0.28;
    let inland = -(side as f64);
    let coastal = nd >= 120 || shallow || area(&shoal[115 * 320..]) >= 350;
    let water = grid(|i| shoal[i] != 0 || deep[i] != 0);
    let make = |mode, bearing, clear, camera, strafe| {
        Some(Plan {
            side,
            mode,
            bearing,
            clear,
            shallow,
            wall,
            camera,
            strafe,
        })
    };
    if ns >= 420 && !front {
        let dry = grid(|i| sand[i] != 0 && blocked[i] == 0);
        let near = center(&dry, &water, 126, 158, side > 0);
        let ahead = center(&dry, &water, 78, 108, side > 0);
        if let Some(target) = ahead.or(near).filter(|_| coastal) {
            let dx = near.unwrap_or(target) - 160.;
            let slope = ahead.zip(near).map_or(0., |(a, b)| a - b);
            let tangent = slope.atan2(52.).to_degrees().clamp(-22., 22.);
            let angle = (target - 160.).atan2(60.).to_degrees().clamp(-45., 45.);
            return make(
                Mode::Sand,
                angle,
                true,
                Some(tangent),
                if dx.abs() >= 12. {
                    dx.signum() as i8
                } else {
                    0
                },
            );
        }
        if locked
            && !coastal
            && part(&dry, [115, 129, 205, 158], |v| v != 0) >= 0.60
            && [103, 183]
                .into_iter()
                .all(|x| part(&dry, [x, 86, x + 34, 126], |v| v != 0) >= 0.55)
        {
            return make(Mode::Dry, 0., true, Some(0.), 0);
        }
    }
    let distance = if nd >= 120 {
        cv.distance(&grid(|i| deep[i] == 0), 320)?
    } else {
        vec![]
    };
    let path = Contour {
        cv,
        side,
        blocked: &blocked,
        water: &water,
        distance: &distance,
    };
    let adjust = |b: f64| {
        if wall {
            inland * 42.
        } else if front && b.abs() < 28. {
            inland * 38.
        } else {
            b
        }
    };
    if ns >= 420 && nw + nd >= 400 && coastal {
        let mut angle = path.follow(Some(&sand), 18.);
        if angle.is_none_or(|v| nd >= 3000 && v * side as f64 > 42.) {
            angle = path.follow(Some(&sand), 5.).or(angle)
        }
        if let Some(v) = angle {
            let b = adjust(v);
            return make(Mode::Sand, b, !front && b.abs() <= 52., None, 0);
        }
    }
    if nd >= 420 && ns + nw >= 1200 {
        let at = distance[142 * 320 + 160];
        if let Some(mut b) = path.follow(None, at.clamp(24., 55.)) {
            if at >= 20. {
                b = (b * inland).min(28.) * inland
            }
            let b = adjust(b);
            let clear = !front && (shallow || lane::forward(m, sea)) && b.abs() <= 52.;
            return make(
                Mode::Deep,
                b,
                clear,
                (shallow && clear).then_some(0.),
                if shallow && clear { -side } else { 0 },
            );
        }
    }
    if nw < 2000 || !shallow {
        return None;
    }
    if !front {
        return make(Mode::Drift, inland * 10., true, Some(0.), -side);
    }
    let lane = |x| part(&blocked, [x, 86, x + 68, 144], |v| v != 0);
    let diff = lane(70) - lane(182);
    let angle = if wall {
        inland * 42.
    } else if diff.abs() <= 0.08 {
        inland * 36.
    } else {
        diff.signum() * 36.
    };
    make(Mode::Drift, angle, false, None, 0)
}
