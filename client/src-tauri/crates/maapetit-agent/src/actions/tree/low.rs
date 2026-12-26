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
