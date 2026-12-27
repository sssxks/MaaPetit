use super::{
    motion::{face, movement, History, Pulse},
    *,
};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};
type Cell = (i32, i32);
const GW: usize = W.div_ceil(6);
const GH: usize = H.div_ceil(6);
const BLOCKED: &str = "起点不在已知可通行区域";
pub(super) const NO_STAND: &str = "剩余目标没有可达的树旁站位，请检查禁行区、地形和扫描范围";
fn cell(p: Point) -> Cell {
    (
        ((p.0 + OX as f64) / 6.).round_ties_even() as i32,
        ((p.1 + OY as f64) / 6.).round_ties_even() as i32,
    )
}
fn center((x, y): Cell) -> Point {
    Point((6 * x - OX) as f64, (6 * y - OY) as f64)
}
fn idx((x, y): Cell) -> usize {
    y as usize * GW + x as usize
}
fn inside((x, y): Cell) -> bool {
    (x as usize) < GW && (y as usize) < GH
}
fn manhattan(a: Cell, b: Cell) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}
fn lerp(a: Point, b: Point, k: f64) -> Point {
    Point(a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
}
fn segment(a: Point, b: Point) -> impl Iterator<Item = Cell> {
    let n = a.dist(b).ceil().max(1.) as i32;
    (0..=n).map(move |i| {
        cell(Point(
            a.0 + (b.0 - a.0) * i as f64 / n as f64,
            a.1 + (b.1 - a.1) * i as f64 / n as f64,
        ))
    })
}
#[derive(Clone)]
struct Grid(Vec<bool>);
impl Grid {
    fn allows(&self, c: Cell) -> bool {
        inside(c) && self.0[idx(c)]
    }
    fn walk(&self, p: Point) -> bool {
        self.allows(cell(p))
    }
    fn ban(&mut self, p: Point, r: i32) {
        let (x, y) = cell(p);
        for i in -r..=r {
            for j in -r..=r {
                let c = (x + i, y + j);
                if i * i + j * j <= r * r && inside(c) {
                    self.0[idx(c)] = false;
                }
            }
        }
    }
    fn clear(&self, a: Point, b: Point) -> bool {
        let mut prev = cell(a);
        segment(a, b).all(|c| {
            let ok = self.allows(c) && self.allows((prev.0, c.1)) && self.allows((c.0, prev.1));
            prev = c;
            ok
        })
    }
    fn floor(atlas: &[u8]) -> Self {
        let mut visible = vec![false; W * H];
        let mut weak = vec![false; W * H];
        for (i, p) in atlas.chunks_exact(3).enumerate() {
            weak[i] = (p[0] as i32) < p[1] as i32 + 18;
        }
        for y in 0..H {
            for x in 0..W {
                let i = y * W + x;
                let p = &atlas[i * 3..];
                let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
                if g == 0 || b >= g + 26 || b >= r + 80 {
                    continue;
                }
                let mut votes = 0;
                for j in [y.saturating_sub(1), y, (y + 1).min(H - 1)] {
                    let row = &weak[j * W..];
                    votes += row[x.saturating_sub(1)] as i32
                        + row[x] as i32
                        + row[(x + 1).min(W - 1)] as i32;
                }
                visible[i] = votes >= 5;
            }
        }
        let mut values = Vec::with_capacity(GW * GH);
        for y in (0..H).step_by(6) {
            for x in (0..W).step_by(6) {
                let mut bright = 0;
                let safe = (-2..=2).all(|dy| {
                    (-2..=2).all(|dx| {
                        let i = (y as i32 + dy).clamp(0, H as i32 - 1) as usize * W
                            + (x as i32 + dx).clamp(0, W as i32 - 1) as usize;
                        bright += i32::from(atlas[3 * i + 1] > 18);
                        visible[i]
                    })
                });
                values.push(safe && bright >= 13);
            }
        }
        Self(values)
    }
    fn neighbours(&self, (x, y): Cell) -> usize {
        (x - 1..=x + 1)
            .map(|i| (y - 1..=y + 1).filter(|&j| self.allows((i, j))).count())
            .sum()
    }
    fn tint(&self, atlas: &[u8], p: Point) -> bool {
        let c = cell(p);
        if self.walk(p) || self.neighbours(c) < 7 {
            return false;
        }
        let (x, y) = (c.0 * 6, c.1 * 6);
        if x < 3 || y < 3 || x + 3 >= W as i32 || y + 3 >= H as i32 {
            return false;
        }
        let mut dark = 0;
        for j in y - 3..=y + 3 {
            for i in x - 3..=x + 3 {
                let v = &atlas[3 * (j as usize * W + i as usize)..];
                let (b, g, r) = (v[0] as i32, v[1] as i32, v[2] as i32);
                if g <= 18 || b >= g + 26 || b >= r + 80 {
                    return false;
                }
                dark += i32::from(b < 85);
            }
        }
        dark >= 25
    }
}
fn aligned(t: Tree, p: Point) -> bool {
    let gap = t.gap(p);
    (2.0..=17.).contains(&gap) && (t.foot().1 - p.1).abs() <= 7f64.min(3. + 0.32 * gap)
}
impl Tree {
    fn gap(self, p: Point) -> f64 {
        (self.center.0 - p.0) * self.side as f64
    }
}
pub(super) struct Visit {
    pub tree: Tree,
    pub at: Point,
    pub steps: Vec<Pulse>,
}
pub(super) struct Route<'a> {
    floor: Grid,
    grid: Grid,
    trees: &'a [Tree],
    atlas: &'a [u8],
    pub left: Vec<Tree>,
    heading: i32,
    last: Option<(Tree, Point)>,
    history: History,
}
impl<'a> Route<'a> {
    pub fn new(s: &'a Selection, atlas: &'a [u8], left: Vec<Tree>, heading: i32) -> Result<Self> {
        let mut floor = Grid::floor(atlas);
        for &p in &s.blocked {
            floor.ban(p, 4);
        }
        let mut grid = floor.clone();
        for &t in &s.trees {
            if !floor.walk(t.center) {
                return Err("所选树位落在禁行区、未扫描区域或水面，请重新选择");
            }
            grid.ban(t.foot(), 1);
        }
        Ok(Self {
            floor,
            grid,
            trees: &s.trees,
            atlas,
            left,
            heading,
            last: None,
            history: History::default(),
        })
    }
    fn clear_of(&self, t: Tree, p: Point, radius: f64) -> bool {
        self.trees
            .iter()
            .all(|q| q.index == t.index || p.dist(q.foot()) > radius)
    }
    fn near(&self, t: Tree, a: Point, b: Point) -> bool {
        self.floor.clear(a, b)
            && self
                .trees
                .iter()
                .filter(|q| q.index != t.index && a.dist(q.foot()) <= a.dist(b) + 10.)
                .all(|q| segment(a, b).all(|c| manhattan(c, cell(q.foot())) > 1))
    }
    pub fn near_target(&self, t: Tree, p: Point) -> bool {
        self.last.is_some_and(|(q, _)| t == q)
            && p.dist(t.foot()) <= 15.
            && self.near(t, p, p)
            && self.clear_of(t, p, p.dist(t.foot()) + 2.)
    }
    fn suitable(&self, t: Tree, p: Point, back: bool) -> bool {
        if back {
            return (3.0..=17.).contains(&t.gap(p))
                && (t.foot().1 - p.1).abs() <= 8.
                && p.dist(t.foot()) <= 17.
                && self.near(t, p, p)
                && self.clear_of(t, p, 14.);
        }
        aligned(t, p)
            && self.clear_of(t, p, p.dist(t.foot()) + 2.)
            && self.near(
                t,
                p,
                Point(p.0 + t.side as f64 * (t.gap(p) - 8.).max(0.), p.1),
            )
    }
    fn path(
        &self,
        at: Point,
        trees: &[Tree],
        preferred: Option<Tree>,
        side: Option<i32>,
    ) -> Result<(Tree, Vec<Point>)> {
        let src = cell(at);
        if !self.grid.allows(src) {
            return Err(BLOCKED);
        }
        let mut goals = HashMap::new();
        for &tree in trees {
            for s in [1, -1] {
                if side.is_some_and(|v| v != s) {
                    continue;
                }
                let t = Tree { side: s, ..tree };
                let dest = cell(t.stand());
                let usable = |p: Point| {
                    self.grid.walk(p)
                        && self.clear_of(t, p, 14.)
                        && self.suitable(t, p, side.is_some())
                };
                let mut insert = |c| {
                    if Some(t) == preferred {
                        goals.insert(c, t);
                    } else {
                        goals.entry(c).or_insert(t);
                    }
                };
                if usable(t.stand()) {
                    insert(dest);
                } else {
                    for x in dest.0 - 1..=dest.0 + 1 {
                        for y in dest.1 - 1..=dest.1 + 1 {
                            let p = center((x, y));
                            if aligned(t, p) && p.dist(t.foot()) <= 17. && usable(p) {
                                insert((x, y));
                            }
                        }
                    }
                }
            }
        }
        if goals.is_empty() {
            return Err(NO_STAND);
        }
        let mut costs = vec![f64::INFINITY; GW * GH];
        let mut parents = vec![src; GW * GH];
        let mut queue = BinaryHeap::from([Reverse((0u64, src))]);
        let mut alt = None;
        costs[idx(src)] = 0.;
        while let Some(Reverse((cost, c))) = queue.pop() {
            let cost = f64::from_bits(cost);
            if cost > costs[idx(c)] {
                continue;
            }
            if alt.is_some_and(|p| cost > costs[idx(p)] + 2.) {
                break;
            }
            if let Some(&t) = goals.get(&c) {
                if preferred.is_none() || preferred == Some(t) {
                    alt = Some(c);
                    break;
                }
                alt.get_or_insert(c);
            }
            for (dx, dy) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                let n = (c.0 + dx, c.1 + dy);
                if !self.grid.allows(n)
                    || !self.grid.allows((n.0, c.1))
                    || !self.grid.allows((c.0, n.1))
                {
                    continue;
                }
                let value = cost + if dx * dy == 0 { 1. } else { 1.414 };
                if value < costs[idx(n)] {
                    costs[idx(n)] = value;
                    parents[idx(n)] = c;
                    queue.push(Reverse((value.to_bits(), n)));
                }
            }
        }
        let mut p = alt.ok_or(NO_STAND)?;
        let t = goals[&p];
        let mut path = Vec::new();
        while p != src {
            path.push(center(p));
            p = parents[idx(p)];
        }
        path.reverse();
        Ok((t, path))
    }
    fn successor(&self, p: Point) -> Result<(Tree, Vec<Point>)> {
        if let Some((prev, _)) = self.last {
            for row in [false, true] {
                let nearby: Vec<_> = self
                    .left
                    .iter()
                    .copied()
                    .filter(|t| {
                        let (x, y) = (
                            (t.center.0 - prev.center.0).abs(),
                            (t.center.1 - prev.center.1).abs(),
                        );
                        if row {
                            y <= 13. && (28.0..=50.).contains(&x)
                        } else {
                            x <= 9. && (24.0..=46.).contains(&y)
                        }
                    })
                    .collect();
                if !nearby.is_empty() {
                    if let Ok(route) = self.path(p, &nearby, None, None) {
                        if route.1.len() <= 15 {
                            return Ok(route);
                        }
                    }
                }
            }
        }
        self.path(p, &self.left, None, None)
    }
    fn waypoint(&self, a: Point, t: Tree, path: &[Point], back: bool) -> Result<Point> {
        let safe = |p: Point| {
            (p.0 - a.0).abs() <= 36.
                && (p.1 - a.1).abs() <= 46.
                && a.dist(p) <= 48.
                && self.grid.clear(a, p)
        };
        let mut goal = if self.clear_of(t, t.stand(), 14.)
            && self.suitable(t, t.stand(), back)
            && safe(t.stand())
        {
            t.stand()
        } else if let Some(&p) = path.iter().take(9).rev().find(|&&p| safe(p)) {
            p
        } else if path.is_empty() && aligned(t, center(cell(a))) && safe(center(cell(a))) {
            center(cell(a))
        } else {
            return Err("无法确认下一段路线的地面");
        };
        let c = cell(goal);
        if self.floor.neighbours(c) == 9 {
            return Ok(goal);
        }
        let p = center(c);
        if aligned(t, p) && self.clear_of(t, p, p.dist(t.foot()) + 2.) && self.grid.clear(a, p) {
            goal = p;
        }
        let d = a.dist(goal);
        if d <= 19. {
            return Ok(goal);
        }
        (14..(d - 4.).ceil() as i32)
            .step_by(6)
            .map(|m| lerp(goal, a, m as f64 / d))
            .find(|&p| self.grid.clear(a, p))
            .ok_or("靠近未知区域时找不到安全减速点")
    }

    fn depart(&self, mut at: Point, tree: Option<Tree>, travel: &mut impl Travel) -> Result<Point> {
        if self.grid.walk(at) {
            return Ok(at);
        }
        let mut t = tree.ok_or(BLOCKED)?;
        if let Some((_, prev)) = self.last.filter(|(q, _)| *q == t) {
            if self.grid.walk(prev)
                && (2.0..=8.).contains(&at.dist(prev))
                && t.gap(at) >= 8.
                && t.gap(prev) >= 8.
                && manhattan(cell(at), cell(prev)) == 1
                && self.floor.tint(self.atlas, at)
            {
                let p = travel.go(&movement(at, prev, self.heading)?, prev)?;
                if self.grid.walk(p) && p.dist(prev) <= 5. {
                    return Ok(p);
                }
                return Err("未能退回上一个有效站位");
            }
            if self.floor.walk(at) && t.gap(at) < -2. {
                t.side *= -1;
            }
        }
        if t.gap(at) < -2. || manhattan(cell(at), cell(t.foot())) > 1 {
            return Err(BLOCKED);
        }
        for (i, distances) in [&[15., 13., 11.][..], &[18., 16., 14., 12.][..]]
            .into_iter()
            .enumerate()
        {
            let Some(goal) = distances
                .iter()
                .map(|d| Point(t.center.0 - t.side as f64 * d, at.1))
                .find(|&p| self.grid.walk(p) && self.near(t, at, p))
            else {
                break;
            };
            let steps = movement(at, goal, self.heading)?;
            if steps.is_empty() {
                break;
            }
            let p = travel.go(&steps, goal)?;
            let advance = t.side as f64 * (at.0 - p.0);
            let short = i == 0
                && p.dist(at) < 2.
                && self.floor.walk(p)
                && (advance >= 0. || p.dist(at) < 0.5 && cell(p) == cell(at) && t.gap(p) >= 6.);
            if !short && (p.dist(goal) > 10. || advance < 1.) {
                break;
            }
            at = p;
            if self.grid.walk(at) {
                return Ok(at);
            }
        }
        Err("无法安全离开上一棵树，请确认位置")
    }
    fn detour(&mut self, p: Point, dest: Point) -> bool {
        let (x, y) = cell(p);
        let (dx, dy) = (dest.0 - p.0, dest.1 - p.1);
        let m = dx.abs().max(dy.abs());
        if !self.grid.walk(p) || m < 4.5 || dx.abs().min(dy.abs()) > 0.6 * m {
            return false;
        }
        let cells = [-1, 0, 1].map(|k| {
            if dx.abs() > dy.abs() {
                (x + dx.signum() as i32, y + k)
            } else {
                (x + k, y + dy.signum() as i32)
            }
        });
        if !cells.into_iter().all(inside) {
            return false;
        }
        for c in cells {
            self.grid.0[idx(c)] = false;
            self.floor.0[idx(c)] = false;
        }
        true
    }
    fn correctable(&self, a: Point, d: Point, b: Point) -> bool {
        if !self.grid.clear(a, b) || !self.grid.clear(b, d) || b.dist(d) > 24. || a.dist(b) < 2. {
            return false;
        }
        let (x, y) = (d.0 - a.0, d.1 - a.1);
        let (u, v) = (b.0 - a.0, b.1 - a.1);
        let real = (u * x + v * y) / (x * x + y * y);
        (0.05..=1.9).contains(&real)
            && ((v * x - u * y) / (x * x + y * y)).abs() <= 0.2f64.min(real * 0.3)
    }
    pub fn approach(
        &mut self,
        start: Point,
        travel: &mut impl Travel,
        back: Option<Tree>,
    ) -> Result<Visit> {
        let side = back.map(|t| -t.side);
        let mut at = self.depart(start, self.last.map(|s| s.0), travel)?;
        let (mut tree, mut path) = if let Some(t) = back {
            self.path(at, &[t], None, side)?
        } else {
            self.successor(at)?
        };
        let (mut stalls, mut approaching, mut backed, mut detour, mut corrected) =
            (0, false, false, false, false);
        for _ in 0..45 {
            if self.suitable(tree, at, back.is_some()) {
                self.last = Some((tree, at));
                let steps = if back.is_some() {
                    Vec::new()
                } else {
                    self.left.retain(|q| q.index != tree.index);
                    face(tree, at, self.heading, approaching)
                };
                return Ok(Visit { tree, at, steps });
            }
            let goal = self.waypoint(at, tree, &path, back.is_some())?;
            let mut target = self.history.correct(at, goal);
            if !self.grid.clear(at, target) {
                target = goal;
            }
            let mut steps = movement(at, target, self.heading)?;
            if steps.is_empty() {
                return Err("站位过近且无法确认朝向");
            }
            if back.is_none() {
                travel.prepare(&mut steps)?;
            }
            let p = travel.go(&steps, goal)?;
            self.history.record(at, goal, p, &steps, self.heading);
            stalls = if p.dist(at) < 2. { stalls + 1 } else { 0 };
            if stalls >= 2 && !self.suitable(tree, p, back.is_some()) {
                if detour || back.is_some() || !self.detour(p, goal) {
                    return Err("连续两次移动无进展，请检查朝向、地形和障碍");
                }
                at = p;
                stalls = 0;
                detour = true;
                approaching = false;
                (tree, path) = self.path(at, &[tree], None, None)?;
                continue;
            }
            if stalls == 0 && p.dist(goal) > 12f64.max(at.dist(goal) * 0.8) {
                if corrected || !self.correctable(at, goal, p) {
                    return Err("移动方向或距离与计划不符，请重新定位");
                }
                corrected = true;
                self.history.clear();
            }
            approaching = tree.side as f64 * (p.0 - at.0) > 2f64.max((p.1 - at.1).abs());
            at = p;
            if !self.suitable(tree, at, back.is_some()) {
                if !self.grid.walk(at) && !backed {
                    at = self.depart(at, Some(tree), travel)?;
                    approaching = false;
                    backed = true;
                }
                (tree, path) = self.path(at, &[tree], Some(tree), side)?;
            }
        }
        Err("未能确认正对树干的站位")
    }
    pub fn realign(&mut self, v: &Visit, travel: &mut impl Travel) -> Result<Visit> {
        let tree = v.tree;
        if self.last != Some((tree, v.at)) || self.left.iter().any(|q| q.index == tree.index) {
            return Err("树位已切换，停止调整");
        }
        let at = travel.go(&[], tree.foot())?;
        let stand = Point(
            tree.center.0 - tree.side as f64 * 14.,
            tree.foot().1 + self.heading as f64,
        );
        let safe = |p| {
            self.near(tree, at, p) && self.suitable(tree, p, false) && self.clear_of(tree, p, 14.)
        };
        if !(2.0..=12.).contains(&tree.gap(at))
            || at.dist(stand) > 15.
            || !safe(stand)
            || !self.grid.walk(stand)
        {
            return Err("树旁没有安全的后退空间，未挥斧");
        }
        let p = travel.go(&movement(at, stand, self.heading)?, stand)?;
        if tree.side as f64 * (at.0 - p.0) < 1.
            || (tree.foot().1 - p.1).abs() > 4.
            || tree.gap(p) < 8.
            || !safe(p)
        {
            return Err("未确认退回通道并正对树干，未挥斧");
        }
        self.last = Some((tree, p));
        Ok(Visit {
            tree,
            at: p,
            steps: face(tree, p, self.heading, false),
        })
    }
    pub fn front(&mut self, t: Tree, at: Point, travel: &mut impl Travel) -> Result<Option<Point>> {
        if self.last.is_none_or(|(q, _)| q != t)
            || self.left.iter().any(|q| q.index == t.index)
            || !self.suitable(t, at, true)
            || !self.grid.walk(at)
        {
            return Ok(None);
        }
        let safe = |p| self.grid.clear(at, p) && self.clear_of(t, p, 14.) && self.near_target(t, p);
        for d in [8., 10., 11.] {
            let goal = Point(t.foot().0 - t.side as f64 * d, t.foot().1 + 10.);
            if !(3.0..=19.).contains(&at.dist(goal)) || !safe(goal) {
                continue;
            }
            let p = travel.go(&movement(at, goal, self.heading)?, goal)?;
            if p.dist(goal) > 5. || !safe(p) {
                return Err("树前复查偏离站位，保留待捡记录");
            }
            self.last = Some((t, p));
            return Ok(Some(p));
        }
        Ok(None)
    }
}
pub(super) trait Travel {
    fn prepare(&mut self, steps: &mut [Pulse]) -> Result;
    fn go(&mut self, steps: &[Pulse], goal: Point) -> Result<Point>;
}
#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_orchard() {
    let path = std::env::var_os("TREE_ORACLE")
        .expect("set TREE_ORACLE to the blind JSON trace in the replay directory");
    let dir = Path::new(&path).parent().unwrap();
    let load = |name: &str| {
        serde_json::from_slice::<Vec<Value>>(&fs::read(dir.join(name)).unwrap()).unwrap()
    };
    fn pulses(steps: &[Pulse]) -> Value {
        json!(steps.iter().map(|p| [p.x, p.y, p.ms]).collect::<Vec<_>>())
    }
    let point = |v: &Value| Point(v[0].as_f64().unwrap(), v[1].as_f64().unwrap());
    for v in load("pulses.json") {
        assert_eq!(
            pulses(&movement(Point(0., 0.), point(&v[0]), v[1].as_i64().unwrap() as i32).unwrap()),
            v[2]
        );
    }
    struct Sim(Vec<Value>);
    impl Travel for Sim {
        fn prepare(&mut self, _: &mut [Pulse]) -> Result {
            Ok(())
        }
        fn go(&mut self, steps: &[Pulse], goal: Point) -> Result<Point> {
            self.0.push(json!([pulses(steps), goal.coords()]));
            Ok(goal)
        }
    }
    for (i, v) in load("routes.json").iter().enumerate() {
        let mut floor = Grid(vec![true; GW * GH]);
        let trees: Vec<_> = v[0]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(index, p)| Tree {
                index,
                center: point(p),
                side: 1,
            })
            .collect();
        for p in v[1].as_array().unwrap() {
            floor.ban(point(p), 4);
        }
        let mut grid = floor.clone();
        for t in &trees {
            grid.ban(t.foot(), 1);
        }
        let mut route = Route {
            grid,
            floor,
            trees: &trees,
            atlas: &[],
            left: trees.clone(),
            heading: 1,
            last: None,
            history: History::default(),
        };
        let mut sim = Sim(Vec::new());
        let got = match route.approach(point(&v[2]), &mut sim, None) {
            Ok(a) => json!([a.tree.name(), a.tree.side, pulses(&a.steps)]),
            Err(e) => json!(e),
        };
        assert_eq!(got, v[4], "case {i}");
        assert_eq!(sim.0.len(), v[3].as_array().unwrap().len(), "case {i}");
        for (j, a) in sim.0.iter().enumerate() {
            assert_eq!(a[0], v[3][j][0], "case {i}, move {j}");
            assert!(
                point(&a[1]).dist(point(&v[3][j][1])) < 1e-6,
                "case {i}, move {j}"
            );
        }
    }
}
pub(super) fn blocked(s: &str) -> bool {
    matches!(
        s,
        BLOCKED | "无法安全离开上一棵树，请确认位置" | "连续两次移动无进展，请检查朝向、地形和障碍"
    )
}
