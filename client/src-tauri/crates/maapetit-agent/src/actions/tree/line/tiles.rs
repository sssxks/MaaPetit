//! Legacy tile route. The desktop task still accepts saved presets and HSV overrides.
use super::super::{super::vision::Frame, axe::ellipse, desktop::Desktop, ridge::lab, Progress};
use super::*;
use serde_json::Value;
#[derive(Clone, Copy, PartialEq)]
enum LightVote {
    Day,
    Night,
    Any,
}
use LightVote::*;
#[derive(Clone)]
enum Style {
    Square,
    Fan,
    Tan,
    Custom(Vec<[i32; 8]>),
}
impl Style {
    fn matches(&self, [h, s, v]: [u8; 3], [b, g, r]: [u8; 3], light: LightVote) -> bool {
        let gr = g as i32 - r as i32;
        let br = b as i32 - r as i32;
        let bg = b as i32 - g as i32;
        let range = |a, c, d, e, f, i| {
            (if a <= c {
                a <= h && h <= c
            } else {
                a <= h || h <= c
            }) && d <= s
                && s <= e
                && f <= v
                && v <= i
        };
        match self {
            Self::Square => {
                light != Night
                    && (range(0, 179, 0, 50, 70, 226) && (-18..=16).contains(&gr) && br >= -32
                        || range(18, 32, 36, 80, 135, 230) && (-16..=-1).contains(&gr) && br >= -62)
                    || light != Day && range(100, 120, 70, 215, 36, 200) && br >= 30 && bg >= 20
            }
            Self::Fan => {
                range(36, 118, 10, 76, 92, 228) && gr >= -4 && br >= -4
                    || range(112, 168, 18, 115, 114, 228) && gr >= -22
                    || range(103, 122, 35, 248, 96, 255) && gr >= 10
            }
            Self::Tan => {
                range(15, 25, 98, 232, 92, 238) && gr <= -25
                    || range(7, 16, 88, 166, 88, 188) && gr <= -24
                    || range(173, 8, 40, 72, 66, 96) && (-25..=-11).contains(&gr)
                    || range(168, 92, 12, 54, 46, 138) && (-18..=14).contains(&gr) && bg <= 4
            }
            Self::Custom(ranges) => ranges.iter().any(|&[a, c, d, e, f, i, j, k]| {
                range(a as u8, c as u8, d as u8, e as u8, f as u8, i as u8) && (j..=k).contains(&gr)
            }),
        }
    }
    fn parse(p: &Value, what: &str, fallback: Self) -> std::result::Result<Self, &'static str> {
        match p[format!("{what}_tile")]
            .as_str()
            .unwrap_or_default()
            .trim()
        {
            "square_stone" => Ok(Self::Square),
            "fan_stone" => Ok(Self::Fan),
            "tan_square" => Ok(Self::Tan),
            "custom" => {
                let mut ranges = Vec::new();
                let err = "地砖色域配置错误，请检查 HSV 上下限。";
                for group in p[format!("custom_{what}_hsv")]
                    .as_str()
                    .unwrap_or_default()
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let mut bounds = [0, 179, 0, 255, 0, 255, -255, 255];
                    let mut tokens = group.split(',');
                    for i in 0..3 {
                        let token = tokens.next().ok_or(err)?;
                        let (a, b) = token.split_once('-').unwrap_or((token, token));
                        let parse = |v: &str| {
                            v.trim()
                                .parse::<i32>()
                                .map(|v| v.clamp(0, if i == 0 { 179 } else { 255 }))
                                .map_err(|_| err)
                        };
                        let (a, b) = (parse(a)?, parse(b)?);
                        bounds[2 * i] = if i > 0 { a.min(b) } else { a };
                        bounds[2 * i + 1] = if i > 0 { a.max(b) } else { b };
                    }
                    if tokens.next().is_some() {
                        return Err(err);
                    }
                    ranges.push(bounds);
                }
                Ok(if ranges.is_empty() {
                    fallback
                } else {
                    Self::Custom(ranges)
                })
            }
            _ => Ok(fallback),
        }
    }
}
pub(in crate::actions::tree) struct Preset {
    path: Style,
    chop: Style,
    min: usize,
    max: usize,
    square: bool,
    anchor: Option<[u8; 3]>,
    light: LightVote,
}
impl Preset {
    pub(in crate::actions::tree) fn parse(p: &Value) -> std::result::Result<Self, &'static str> {
        let legacy = [
            "path_tile",
            "chop_tile",
            "custom_path_hsv",
            "custom_chop_hsv",
        ]
        .iter()
        .all(|&k| p[k].as_str().is_none_or(str::is_empty));
        let base = &p["tile_preset"];
        let fan = legacy
            && !base.is_null()
            && base != "square_stone_tan"
            && base["base"] != "square_stone_tan";
        let style = |what: &str, fallback: Style| {
            if legacy {
                if let Some(rows) = base[format!("{what}_ranges")]
                    .as_array()
                    .filter(|v| !v.is_empty())
                {
                    let keys = [
                        "h_min",
                        "h_max",
                        "s_min",
                        "s_max",
                        "v_min",
                        "v_max",
                        "min_g_minus_r",
                        "max_g_minus_r",
                    ];
                    let defaults = [0, 179, 0, 255, 0, 255, -255, 255];
                    return Ok(Style::Custom(
                        rows.iter()
                            .filter(|v| v.is_object())
                            .map(|r| {
                                std::array::from_fn(|i| {
                                    r[keys[i]].as_i64().map_or(defaults[i], |n| n as i32)
                                })
                            })
                            .collect(),
                    ));
                }
            }
            Style::parse(p, what, fallback)
        };
        let path = style("path", if fan { Style::Fan } else { Style::Square })?;
        let square = matches!(path, Style::Square) || legacy && !fan;
        let area = |k: &str, d| {
            if legacy {
                base[k].as_u64().unwrap_or(d) as usize
            } else {
                d as usize
            }
        };
        let min = area("chop_min_component_area", 320).max(40);
        Ok(Self {
            path,
            chop: style("chop", Style::Tan)?,
            min,
            max: area("chop_max_component_area", 16000).max(min.saturating_add(1)),
            square,
            anchor: None,
            light: Any,
        })
    }
    fn calibrate(&mut self, img: &[u8], column: Option<f64>) {
        let mut samples = Vec::new();
        let mut day = 0;
        let mut night = 0;
        let ox = column.unwrap_or(640.).round_ties_even() as usize;
        for y in 275usize..=625 {
            for x in ox - 175..=ox + 175 {
                let d = x.abs_diff(ox).pow(2) + y.abs_diff(450).pow(2);
                if d > 175 * 175 || hud(x, y) || player(x, y) {
                    continue;
                }
                let p = img.as_chunks::<3>().0[y * W + x];
                let [b, g, r] = p.map(i32::from);
                let color = hsv(r, g, b);
                if !self.path.matches(color, p, Any) {
                    continue;
                }
                if matches!(self.path, Style::Square) {
                    if self.path.matches(color, p, Night) {
                        night += 1;
                    } else if !self.chop.matches(color, p, Any) {
                        day += 1;
                    }
                }
                if column.is_none() || x.abs_diff(ox) <= 42 {
                    samples.push((d, p, color));
                }
            }
        }
        let light = if night >= 300 && night >= day {
            Night
        } else if day >= 300 && night * 8 <= day {
            Day
        } else {
            Any
        };
        samples.retain(|&(_, p, c)| self.path.matches(c, p, light));
        if samples.len() < if column.is_some() { 120 } else { 180 } {
            return;
        }
        if samples.len() > 1500 {
            samples.select_nth_unstable_by_key(1499, |v| v.0);
            samples.truncate(1500);
        }
        let labs: Vec<_> = samples.iter().map(|p| lab(p.1)).collect();
        let anchor = std::array::from_fn(|i| {
            median(&mut labs.iter().map(|p| p[i]).collect::<Vec<_>>()).round_ties_even() as u8
        });
        self.anchor = Some(anchor);
        self.light = light;
    }
    fn masks(&self, img: &[u8]) -> Masks {
        let mut path = vec![0; SIZE];
        let mut chop = vec![0; SIZE];
        let mut canopy = vec![0; SIZE];
        let relative = matches!(self.path, Style::Fan) && matches!(self.chop, Style::Tan);
        let (ta, tb, gate) = if self.square {
            (6, 10, 30)
        } else {
            (17, 17, 25)
        };
        let mut cache = None;
        for (i, &p) in img.as_chunks::<3>().0.iter().enumerate() {
            if hud(i % W, i / W) {
                continue;
            }
            let [b, g, r] = p.map(i32::from);
            let [h, s, v] = hsv(r, g, b);
            let gr = g - r;
            let mut road = self.path.matches([h, s, v], p, self.light);
            let mut task = self.chop.matches([h, s, v], p, Any);
            if let Some([l0, a0, b0]) = self.anchor {
                let [l, aa, bb] = if let Some((_, c)) = cache.filter(|&(prev, _)| p == prev) {
                    c
                } else {
                    let c = lab(p);
                    cache = Some((p, c));
                    c
                };
                road = road && bb.abs_diff(b0) <= gate
                    || aa.abs_diff(a0) <= ta
                        && bb.abs_diff(b0) <= tb
                        && l.abs_diff(l0) <= 58
                        && aa >= 113;
                if relative
                    && (22..=68).contains(&(bb as i32 - b0 as i32))
                    && l >= 42
                    && bb >= 128
                    && b - g <= 4
                {
                    task |= s >= 58 && aa >= 126 && (h <= 24 || h >= 169) && gr <= -12
                        || s < 58 && aa >= 119 && (h <= 92 || h >= 168) && (-18..=14).contains(&gr);
                }
            }
            if road {
                path[i] = 255;
            } else if task && !player(i % W, i / W) {
                chop[i] = 255;
            } else if (62..=178).contains(&v)
                && (51..=98).contains(&h)
                && (50..=185).contains(&s)
                && gr < 66
                || (108..=178).contains(&v) && (45..=50).contains(&h) && (75..=142).contains(&s)
                || (22..62).contains(&v) && (51..=59).contains(&h) && (80..=185).contains(&s)
                || (18..62).contains(&v) && (73..=104).contains(&h) && (50..=210).contains(&s)
            {
                canopy[i] = 255;
            }
        }
        let mut tmp = vec![0; SIZE];
        let mut clean = |m: &[u8]| {
            let mut m = ellipse(&ellipse(m, W, 1, false), W, 1, true);
            for d in [true, false] {
                mask::morph(&mut m, &mut tmp, 3, 3, d);
            }
            m
        };
        let path = mask::filter(clean(&path), |r| r.area >= 220);
        let mut distance: Vec<_> = path
            .iter()
            .map(|&v| if v > 0 { 0u32 } else { 100000 })
            .collect();
        if path.iter().filter(|&&v| v > 0).take(500).count() >= 500 {
            for reverse in [false, true] {
                for n in 0..SIZE {
                    let i = if reverse { SIZE - 1 - n } else { n };
                    let mut d = distance[i];
                    for (off, c) in [(1, 955), (W, 955), (W + 1, 1369), (W - 1, 1369)] {
                        let j = if reverse {
                            i + off
                        } else {
                            i.wrapping_sub(off)
                        };
                        if j < SIZE && (i % W).abs_diff(j % W) <= 1 {
                            d = d.min(distance[j] + c);
                        }
                    }
                    distance[i] = d;
                }
            }
        } else {
            distance.fill(0);
        }
        let mut regions = Vec::new();
        mask::components(clean(&chop), |r, pts| {
            let min = if (r.cx - 640.).abs() <= 84. && (305.0..=498.).contains(&r.cy) {
                self.min.min(135)
            } else {
                self.min
            };
            if (min..=self.max).contains(&r.area)
                && r.w <= 165
                && r.h <= 145
                && pts
                    .iter()
                    .any(|&i| distance[i] <= 75000 || radius(i) <= 84 * 84)
            {
                regions.push((r, pts.to_vec()));
            }
        });
        chop.fill(0);
        for (r, pts) in &regions {
            if (566.0..=716.).contains(&r.cx)
                && (308.0..=406.).contains(&r.cy)
                && r.area < 920
                && r.w <= 46
                && !regions.iter().any(|(q, _)| {
                    (q.cy - r.cy).abs() <= 32. && (q.cx - 640.) * (r.cx - 640.) < -100.
                })
            {
                continue;
            }
            for &i in pts {
                chop[i] = 255;
            }
        }
        Masks { path, chop, canopy }
    }
}
fn radius(i: usize) -> usize {
    (i % W).abs_diff(640).pow(2) + (i / W).abs_diff(450).pow(2)
}
struct Masks {
    path: Vec<u8>,
    chop: Vec<u8>,
    canopy: Vec<u8>,
}

fn count(m: &[u8], x: usize, y: usize, w: usize, h: usize) -> usize {
    (y..y + h)
        .map(|y| {
            m[y * W + x..y * W + x + w]
                .iter()
                .filter(|&&v| v > 0)
                .count()
        })
        .sum()
}
fn mid(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2] + v[(v.len() - 1) / 2]) * 0.5
}
fn trimmed(pts: &[usize]) -> (f64, f64) {
    let axis = |mut v: Vec<usize>| {
        v.sort_unstable();
        let quantile = |p: f64| {
            let i = p * (v.len() - 1) as f64;
            v[i as usize] as f64 * (1. - i.fract()) + v[i.ceil() as usize] as f64 * i.fract()
        };
        0.5 * (quantile(0.05) + quantile(0.95))
    };
    (
        axis(pts.iter().map(|i| i % W).collect()) - 640.,
        axis(pts.iter().map(|i| i / W).collect()) - 450.,
    )
}
fn road_center(path: &[u8]) -> Option<f64> {
    for band in [490..532, 235..325] {
        let mut centers = Vec::new();
        for y in band.step_by(2) {
            let mut row = Vec::new();
            let mut pixels: Vec<usize> = (470..810).filter(|x| path[y * W + x] > 0).collect();
            while !pixels.is_empty() {
                let n = pixels
                    .windows(2)
                    .position(|p| p[1] - p[0] > 3)
                    .map_or(pixels.len(), |i| i + 1);
                let (a, b) = (pixels[0], pixels[n - 1]);
                if n >= 12 && a > 470 && b < 809 && b - a < 140 {
                    row.push((a + b) as f64 * 0.5);
                }
                pixels.drain(..n);
            }
            if let Some(x) = row
                .into_iter()
                .min_by(|a, b| (a - 640.).abs().total_cmp(&(b - 640.).abs()))
            {
                centers.push(x);
            }
        }
        if centers.len() >= 6 {
            return Some(mid(centers));
        }
    }
    None
}
fn pieces(chop: &[u8], rail: f64) -> Vec<Tile> {
    let mut joined = chop.to_vec();
    let mut strip: Vec<_> = chop
        .chunks_exact(W)
        .flat_map(|row| row[574..706].iter().copied())
        .collect();
    let mut tmp = vec![0; strip.len()];
    for d in [true, false] {
        mask::rect::<132>(&mut strip, &mut tmp, 39, 4, d);
    }
    for (row, s) in joined.chunks_exact_mut(W).zip(strip.chunks_exact(132)) {
        row[574..706].copy_from_slice(s);
    }
    let mut groups = Vec::new();
    mask::components(joined, |r, p| {
        if r.w <= 170 && r.h <= 130 && r.area >= 60 {
            groups.push((trimmed(p), [r.x, r.x + r.w, r.y, r.y + r.h], p.to_vec()));
        }
    });
    'outer: loop {
        for i in 0..groups.len() {
            for j in i + 1..groups.len() {
                let ((x, y), a, _) = &groups[i];
                let ((u, v), b, _) = &groups[j];
                let bounds = [
                    a[0].min(b[0]),
                    a[1].max(b[1]),
                    a[2].min(b[2]),
                    a[3].max(b[3]),
                ];
                if (x - u).abs() <= 55.
                    && (y - v).abs() <= 40.
                    && bounds[1] - bounds[0] <= 170
                    && bounds[3] - bounds[2] <= 130
                {
                    let (_, _, p) = groups.remove(j);
                    let g = &mut groups[i];
                    g.2.extend(p);
                    g.0 = trimmed(&g.2);
                    g.1 = bounds;
                    continue 'outer;
                }
            }
        }
        break;
    }
    let mut tiles: Vec<_> = groups
        .into_iter()
        .filter_map(|((dx, dy), [left, right, ..], p)| {
            let offset = dx + 640. - rail;
            if p.len() < 200 || !(-185.0..=95.).contains(&dy) || offset.abs() > 155. {
                return None;
            }
            Some(Tile {
                dx,
                dy,
                left,
                right,
                area: p.len(),
                side: if offset.abs() < 50. {
                    0
                } else {
                    offset.signum() as i32
                },
            })
        })
        .collect();
    tiles.sort_by(|a, b| a.dy.abs().total_cmp(&b.dy.abs()));
    tiles
}
#[derive(Clone, Copy, Default)]
struct Cell {
    road: bool,
    task: bool,
    canopy: f64,
    dy: f64,
    reach: usize,
}
struct Grid {
    view: View,
    neighbors: [Cell; 4],
    near: bool,
    feet: f64,
    stand: Option<(f64, f64)>,
    wide: [f64; 2],
    foreground: f64,
    central: f64,
}
fn index(k: i32) -> usize {
    k.rem_euclid(4) as usize
}
impl Grid {
    fn cell(&self, k: i32) -> Cell {
        self.neighbors[index(k)]
    }
    fn far(&self, k: i32) -> Option<Branch> {
        self.view.branches.iter().find(|b| b.side == k).copied()
    }
    fn cols(&self, k: i32) -> i32 {
        self.far(k).map_or(0, |t| t.reach)
    }
    fn orient(&self) -> i32 {
        let side = self.cell(1).road || self.cell(-1).road;
        if self.cell(0).road || self.view.ahead >= if side { 1200 } else { 300 } {
            return 0;
        }
        for any in [false, true] {
            if let Some(k) = [2, -1, 1]
                .into_iter()
                .filter(|&k| self.cell(k).road || any && self.cell(k).task)
                .max_by_key(|&k| self.cell(k).reach)
            {
                return k;
            }
        }
        0
    }
    fn face(&self, bgr: &[u8]) -> &'static str {
        let mut trunk = vec![0; SIZE];
        for y in 272..503 {
            for x in 462..819 {
                let i = y * W + x;
                if player(x, y) || !(484..=31684).contains(&radius(i)) {
                    continue;
                }
                let [b, g, r] = bgr.as_chunks::<3>().0[i].map(i32::from);
                let [h, s, v] = hsv(r, g, b);
                if (h <= 16 || h >= 166)
                    && (44..=248).contains(&s)
                    && (16..=112).contains(&v)
                    && r - g >= 6
                {
                    trunk[i] = 255;
                }
            }
        }
        let mut best = 0.;
        let (mut x, mut y) = (0., 0.);
        mask::components(
            ellipse(&ellipse(&trunk, W, 3, true), W, 3, false),
            |r, _| {
                let score = r.area as f64 / (r.cx - 640.).hypot(r.cy - 450.).max(40.);
                if r.area >= 160 && score > best {
                    best = score;
                    x = r.cx - 640.;
                    y = (r.cy - 450.) / 0.75;
                }
            },
        );
        let free = |i: usize| !self.neighbors[i].road && !self.neighbors[i].task;
        let keys = ["forward", "right", "backward", "left"];
        let mut dirs = [(-y, 0), (x, 1), (y, 2), (-x, 3)];
        dirs.sort_by(|a, b| b.0.total_cmp(&a.0));
        if let Some(&(_, i)) = dirs.iter().find(|&&(d, i)| d > 8. && free(i)) {
            return keys[i];
        }
        let first = (0..4).find(|&i| free(i)).unwrap_or(0);
        let best = (0..4)
            .rev()
            .filter(|&i| free(i))
            .max_by(|&a, &b| {
                self.neighbors[a]
                    .canopy
                    .total_cmp(&self.neighbors[b].canopy)
            })
            .unwrap_or(0);
        keys[if self.neighbors[best].canopy >= 0.14 {
            best
        } else {
            first
        }]
    }
}
impl Masks {
    fn observe(mut self, tiles: bool) -> Grid {
        let mut near = 0;
        let (mut task, mut inner, mut road) = (0, 0, 0);
        let mut pts = Vec::new();
        for y in 282..=618 {
            for x in 472..=808 {
                let i = y * W + x;
                let d = radius(i);
                if d <= 168 * 168 && (self.chop[i] | self.path[i]) != 0 {
                    near += 1;
                }
                if d <= 58 * 58 {
                    if self.chop[i] > 0 {
                        task += 1;
                        inner += usize::from(d <= 46 * 46);
                    }
                    road += usize::from(self.path[i] > 0);
                }
                if self.chop[i] > 0 && (578..702).contains(&x) && (404..496).contains(&y) {
                    pts.push(i);
                }
            }
        }
        let feet = count(&self.path, 594, 416, 92, 68) as f64 / 6256.;
        let ratio = count(&self.chop, 594, 416, 92, 68) as f64 / 6256.;
        let stand = (pts.len() >= 160).then(|| trimmed(&pts)).filter(|&(x, y)| {
            ratio >= 0.16 && ratio >= feet * 0.75
                || task >= (road as f64 * 0.55) as usize
                    && (task >= 360 || inner >= 220)
                    && x.hypot(y) <= 48.
        });
        let skew = yaw::edges(&self.path, &self.chop);
        for y in 306..459 {
            for x in 607..679 {
                if player(x, y) {
                    self.path[y * W + x] = 0;
                }
            }
        }
        let mut joined = self.path.clone();
        mask::morph(&mut joined, &mut vec![0; SIZE], 1, 1, true);
        mask::components(joined, |r, p| {
            if r.x >= 565
                && r.x + r.w <= 715
                && r.y >= 290
                && r.y + r.h <= 500
                && p.iter().filter(|&&i| self.path[i] > 0).count() <= 1400
            {
                for &i in p {
                    self.path[i] = 0;
                }
            }
        });
        let rail = road_center(&self.path);
        let reference = rail.unwrap_or(640.);
        let mut view = View {
            rail,
            skew,
            ahead: count(&self.path, 490, 320, 300, 62) as i32,
            behind: count(
                &self.path,
                reference.round_ties_even() as usize - 60,
                235,
                120,
                95,
            ) as i32,
            ..View::default()
        };
        if tiles {
            view.tiles = pieces(&self.chop, reference);
        }
        let neighbors = [(640, 375), (740, 450), (640, 525), (540, 450)].map(|(x, y)| {
            let path = count(&self.path, x - 43, y - 29, 86, 58);
            let chop = count(&self.chop, x - 43, y - 29, 86, 58);
            let canopy = count(&self.canopy, x - 43, y - 29, 86, 58) as f64 / 4988.;
            let task = chop >= 998 && chop * 4 >= path * 3;
            let mut total = 0;
            let mut n = 0;
            for j in y - 35..y + 35 {
                let hits = count(&self.path, x - 49, j, 98, 1);
                total += hits * j;
                n += hits;
            }
            let dy = if n > 0 {
                total as f64 / n as f64 - 450.
            } else {
                0.
            };
            Cell {
                road: !task && path >= 499,
                task,
                canopy,
                dy,
                reach: path,
            }
        });
        for (side, xs) in [(-1, 0..520), (1, 760..1280)] {
            let mut rows = Vec::new();
            let mut reach = 0;
            for x in xs {
                let before = rows.len();
                for y in 350..530 {
                    if self.path[y * W + x] > 0 {
                        rows.push(y as f64);
                    }
                }
                if rows.len() - before < 24 {
                    rows.truncate(before);
                } else {
                    reach += 1;
                }
            }
            if reach > 0 {
                view.branches.push(Branch {
                    side,
                    dy: mid(rows).floor() - 450.,
                    reach,
                    jog: false,
                });
            }
        }
        let box_ratio = |x, y, w, h| count(&self.canopy, x, y, w, h) as f64 / (w * h) as f64;
        Grid {
            view,
            neighbors,
            near: near >= 260,
            stand,
            feet,
            wide: [280, 715].map(|x| box_ratio(x, 300, 285, 330)),
            foreground: box_ratio(430, 460, 420, 240),
            central: box_ratio(570, 385, 140, 110),
        }
    }
}
impl Reader<Frame<'_>> for Preset {
    fn read(&mut self, f: &Frame<'_>, tiles: bool) -> View {
        self.masks(f.bgr()).observe(tiles).view
    }
    fn skew(&mut self, f: &Frame<'_>, _: bool) -> Option<f64> {
        let m = self.masks(f.bgr());
        yaw::edges(&m.path, &m.chop)
    }
}
fn ground(f: &Frame<'_>) -> Vec<u8> {
    let p = f.bgr().as_chunks::<3>().0;
    (201..561)
        .flat_map(|y| {
            p[y * W + 230..y * W + 1049]
                .iter()
                .copied()
                .map(super::super::food::gray)
        })
        .collect()
}
fn nudge(h: &impl Host, x: f64, y: f64, tol: f64, max: f64) -> Result {
    if x.abs() > 18. * tol {
        h.hold(key(x.signum() as i32), (x.abs() * 0.0022).clamp(0.045, max))?;
    }
    if y.abs() > 15. * tol {
        h.hold(
            if y > 0. { "backward" } else { "forward" },
            (y.abs() * 0.0022 * 1.15).clamp(0.045, max),
        )?;
    }
    Ok(())
}
impl Preset {
    fn turn(&mut self, h: &Desktop<'_>, yaw: &mut Yaw, k: i32) -> Result {
        yaw.quarter(h, k, |f| self.skew(f, true))
    }
    fn start(&mut self, h: &Desktop<'_>, yaw: &mut Yaw, align: bool) -> Result {
        h.equip(None)?;
        h.walking()?;
        if align {
            yaw::top(h, 7, 200)?;
        }
        let f = h.capture().ok_or(Stop::MissingFrame)?;
        self.calibrate(f.bgr(), None);
        let mut g = self.masks(f.bgr()).observe(false);
        if !g.near && align && (g.foreground >= 0.16 || g.central >= 0.20) {
            self.turn(h, yaw, if g.wide[1] <= g.wide[0] { -1 } else { 1 })?;
            if let Some(f) = h.capture() {
                self.calibrate(f.bgr(), None);
                g = self.masks(f.bgr()).observe(false);
            }
        }
        if !g.near {
            h.log("未在角色脚下或周围检测到地砖，请站在路线起点地砖上启动。");
            return Err(Stop::NoStartLine);
        }
        if align {
            yaw.align(h, 7, |f| self.skew(f, false))?;
            if let Some(next) = h.capture() {
                self.calibrate(next.bgr(), None);
                let k = self.masks(next.bgr()).observe(false).orient();
                if k != 0 {
                    self.turn(h, yaw, k)?;
                    if let Some(after) = h.capture() {
                        self.calibrate(after.bgr(), Some(640.));
                    }
                }
            }
        }
        h.log("自动砍树已启动（地砖路线）。");
        Ok(())
    }
    fn servo(&self, h: &Desktop<'_>, mut g: Grid, step: f64) -> Result {
        for _ in 0..7 {
            h.check()?;
            let target = if g.cell(0).task {
                g.view
                    .tiles
                    .iter()
                    .filter(|t| t.side == 0 && t.dy < -45.)
                    .map(|t| (t.dx, t.dy))
                    .next()
            } else {
                g.stand
            };
            if let Some((x, y)) = target {
                if g.stand.is_some() && x.abs() <= 18. && y.abs() <= 15. {
                    break;
                }
                if x.hypot(y) <= 36. {
                    nudge(h, x, y, 0.75, 0.12)?;
                } else {
                    h.hold("forward", (y.abs() * 0.0023).clamp(0.08, step))?;
                    if x.abs() > 17. {
                        h.hold(
                            key(x.signum() as i32),
                            (x.abs() * 0.0022).clamp(0.045, 0.07),
                        )?;
                    }
                }
            } else {
                h.hold("forward", step.min(0.16))?;
            }
            h.wait(0.06)?;
            let Some(next) = h.capture() else { break };
            g = self.masks(next.bgr()).observe(true);
            if g.stand
                .is_some_and(|(x, y)| x.abs() <= 24. && y.abs() <= 21.)
            {
                break;
            }
        }
        Ok(())
    }
    fn corner(&mut self, h: &Desktop<'_>, mut g: Grid, k: i32, hidden: bool) -> Result {
        for _ in 0..2 {
            let y = if hidden {
                g.far(k).map_or(0., |b| b.dy)
            } else {
                g.cell(k).dy
            };
            if y.abs() <= if hidden { 25. } else { 12. } {
                break;
            }
            if y < 0. {
                h.hold("forward", (-y / 160.).clamp(0.08, 0.14))?;
            } else {
                h.hold(
                    "backward",
                    (y / 160.).clamp(0.05, 0.12) + if hidden { 0.135 } else { 0. },
                )?;
            }
            h.wait(0.05)?;
            let Some(next) = h.capture() else { break };
            g = self.masks(next.bgr()).observe(false);
        }
        Ok(())
    }
    pub(in crate::actions::tree) fn run(
        mut self,
        h: &Desktop<'_>,
        cfg: &Plan,
        stats: &mut Progress,
    ) -> Result {
        let mut yaw = Yaw::default();
        self.start(h, &mut yaw, cfg.align)?;
        let mut track = track::Track::default();
        let (mut speed, mut movement, mut distance) = (260f64, 0f64, 1e6);
        let (mut facing, mut skip, mut last, mut off, mut stalls) = (0, 0, 0, 0, 0);
        let (mut chain, mut inline, mut since) = (false, false, 0.);
        let mut ahead: Option<f64> = None;
        let mut rail = None;
        let mut prev: Option<Vec<u8>> = None;
        let mut probe: Option<(f64, View)> = None;
        let (mut end, mut probes, mut probed, mut blocked, mut known, mut confirmed) =
            (0, 0, 0f64, false, false, false);
        while stats.steps - last < cfg.budget {
            h.check()?;
            let Some(f) = h.patrol_frame(false)? else {
                if cfg.align {
                    yaw::top(h, 4, 180)?;
                    yaw.align(h, 4, |f| self.skew(f, false))?;
                }
                prev = None;
                rail = None;
                probe = None;
                chain = false;
                continue;
            };
            if h.vitality(&f) {
                return Err(Stop::Vitality);
            }
            let (mut f, n) = h.stamina(f, cfg.chop.eat, None)?;
            stats.eaten += n;
            let cruise = std::mem::take(&mut chain);
            if cfg.on_move && cruise && n == 0 {
                h.pickup_walking(&f)?;
            }
            if let Some(before) = prev.take() {
                let diff = before
                    .iter()
                    .zip(ground(&f))
                    .map(|(a, b)| a.abs_diff(b) as u32)
                    .sum::<u32>() as f64
                    / before.len() as f64;
                stalls = if diff < 1.2 { stalls + 1 } else { 0 };
            }
            let mut g = self.masks(f.bgr()).observe(true);
            if stats.steps > 0 && stats.steps % 6 == 0 {
                if let Some(x) = g.view.rail.filter(|x| (x - 640.).abs() <= 34.) {
                    self.calibrate(f.bgr(), Some(x));
                    g = self.masks(f.bgr()).observe(true);
                }
            }
            if cfg.align
                && (stats.steps > 0 && stats.steps % 5 == 0
                    || g.view.rail.is_some_and(|x| (x - 640.).abs() > 34.))
                && g.view.skew.is_some_and(|a| a.abs() > 6.5)
            {
                yaw.align(h, 3, |f| self.skew(f, false))?;
                if let Some(next) = h.capture() {
                    f = next;
                    g = self.masks(f.bgr()).observe(true);
                }
                rail = None;
                probe = None;
            }
            let v = &g.view;
            if let Some((t, old)) = probe.take().filter(|_| stalls == 0) {
                if let Some(moved) =
                    track::progress(&old, v, movement, route::delta(v.rail, old.rail))
                {
                    speed =
                        (speed + ((moved - 15.) / (t - 0.08).max(0.05)).clamp(110., 360.)) * 0.5;
                    movement = moved;
                }
            }
            let shift = route::delta(v.rail, rail);
            rail = v.rail;
            let target = track.update(v, movement, shift, false);
            since += movement;
            distance += movement;
            ahead = v
                .tiles
                .iter()
                .filter(|t| t.side == 0 && t.dy <= -45. && !track.remembered(t.dx, t.dy, 55.))
                .map(|t| t.dy)
                .max_by(f64::total_cmp)
                .or_else(|| ahead.map(|y| y + movement))
                .filter(|&y| y <= 20.);
            movement = 0.;
            if inline && g.stand.is_none() && since >= 40. {
                inline = false;
            }
            if distance >= 40.
                && v.rail.is_some_and(|x| (x - 640.).abs() > 34.)
                && (g.feet < 0.16 || g.stand.is_some())
            {
                if off < 3 {
                    off += 1;
                    let (x, k) = center(h, &mut self, 34., 0.)?;
                    if k != 0 {
                        facing = k;
                    }
                    track.shift(route::delta(x, rail), 0.);
                    rail = x;
                    continue;
                }
            } else {
                off = 0;
            }
            let can_inline = rail.is_none() || v.tiles.iter().any(|t| t.side == 0 && t.dy > -45.);
            let outcome =
                if g.stand.is_some() && can_inline && !inline && !track.remembered(0., 0., 60.) {
                    for _ in 0..3 {
                        let Some((x, y)) = g.stand else { break };
                        if x.abs() <= 18. && y.abs() <= 15. {
                            break;
                        }
                        nudge(h, x, y, 1., 0.11)?;
                        h.wait(0.06)?;
                        let Some(next) = h.capture() else { break };
                        f = next;
                        g = self.masks(f.bgr()).observe(false);
                    }
                    let face = g.face(f.bgr());
                    let outcome = Chop {
                        face,
                        facing: false,
                        ..cfg.chop
                    }
                    .execute(h, f, &mut stats.eaten, None)
                    .map(drop);
                    inline = true;
                    since = 0.;
                    ahead = None;
                    rail = None;
                    let live = h.capture().map(|f| self.read(&f, true));
                    let t = Tile {
                        dx: 0.,
                        dy: 0.,
                        side: 0,
                        area: 0,
                        left: 0,
                        right: 0,
                    };
                    track.anchor(t, t, 0., live);
                    Some(outcome)
                } else if let Some(t) = target.confirm {
                    let (tile, outcome) = station(
                        h,
                        &mut self,
                        f,
                        t,
                        if cruise { 0 } else { facing },
                        cruise,
                        speed,
                        &cfg.chop,
                        &mut stats.eaten,
                    )?;
                    if let Err(e) = outcome {
                        if !matches!(e, Stop::NoTree | Stop::Vitality) {
                            return Err(e);
                        }
                    }
                    let (x, k) = center(h, &mut self, 45., 0.10)?;
                    facing = k;
                    let live = h.capture().map(|f| self.read(&f, true));
                    track.anchor(t, tile, route::delta(x, rail), live);
                    rail = x;
                    stats.steps += 1;
                    Some(outcome)
                } else {
                    let north = g.cell(0);
                    let side = g.cell(-1).road || g.cell(1).road;
                    let go = north.road
                        || v.behind >= 400
                        || !side && (v.ahead >= 200 || target.approach.is_some());
                    if !go && north.task && !inline {
                        self.servo(h, g, cfg.step)?;
                        stats.steps += 1;
                        movement = 75.;
                        end = 0;
                        continue;
                    }
                    if go || ahead.is_some_and(|y| y < -8.) {
                        end = 0;
                        probes = 0;
                        probed = 0.;
                        known = false;
                        let dead = if cruise { 0.08 } else { 0.14 };
                        let dur = if let Some(y) = target.approach {
                            (dead + (-y - if y < -90. { 40. } else { 10. }) / speed)
                                .clamp(0.08, 0.45)
                        } else if let Some(y) = ahead.filter(|&y| y < -8.) {
                            (dead + (-y - 4.) / speed).clamp(0.08, 0.30)
                        } else if v.behind >= 400 {
                            cfg.step.max(0.45)
                        } else {
                            cfg.step
                        };
                        let dx = rail.unwrap_or(640.) - 640.;
                        if stalls >= 3 && rail.is_some() {
                            if dx.abs() > 14. {
                                h.hold(
                                    key(dx.signum() as i32),
                                    (dx.abs() * 0.0047).clamp(0.07, 0.13),
                                )?;
                            }
                            stalls = 0;
                        }
                        prev = Some(ground(&f));
                        chain = true;
                        if cruise && dur >= 0.30 {
                            probe = Some((dur, g.view));
                        }
                        let trim = if distance < 40. {
                            0.
                        } else if stalls >= 1 && dx.abs() > 4. {
                            dx.signum() * dx.abs().max(30.)
                        } else {
                            dx
                        };
                        route::forward(h, dur, trim)?;
                        movement = speed * (dur - dead).max(0.);
                        stats.steps += 1;
                        if cfg.align && stats.steps % 10 == 0 {
                            yaw::top(h, 1, 140)?;
                        }
                        continue;
                    }
                    let turn = [1, -1]
                        .into_iter()
                        .filter(|&k| g.cell(k).road && (k != skip || distance >= 75.))
                        .max_by_key(|&k| g.cell(k).reach);
                    let hidden = turn.is_none();
                    let turn = turn.or_else(|| {
                        [1, -1]
                            .into_iter()
                            .filter(|&k| {
                                g.cols(k) >= 50
                                    && (k != skip || distance >= 200.)
                                    && g.far(k).is_some_and(|b| (-110.0..=70.).contains(&b.dy))
                            })
                            .max_by_key(|&k| g.cols(k))
                    });
                    if let Some(k) = turn {
                        self.corner(h, g, k, hidden)?;
                        self.turn(h, &mut yaw, k)?;
                        confirmed = hidden;
                        skip = k;
                    } else {
                        known |= v.behind >= 150;
                        let road = known || confirmed && distance < 400.;
                        if !blocked && probes < if road { 7 } else { 3 } && north.canopy >= 0.32 {
                            probes += 1;
                            prev = Some(ground(&f));
                            h.hold("forward", cfg.step)?;
                            h.wait(0.06)?;
                            movement = speed * (cfg.step - 0.08);
                            probed += cfg.step - 0.08;
                            stats.steps += 1;
                            continue;
                        }
                        if probed > 0. && !road {
                            h.hold("backward", (0.215 + probed).min(1.2))?;
                            h.wait(0.05)?;
                            movement = -speed * probed;
                            probed = 0.;
                            blocked = true;
                            end = 0;
                            rail = None;
                            stats.steps += 1;
                            continue;
                        }
                        end += 1;
                        if end < 2 {
                            if cfg.align {
                                yaw::top(h, 2, 150)?;
                            }
                            h.wait(0.16)?;
                            continue;
                        }
                        if !cfg.align {
                            return Ok(());
                        }
                        let mut sides = [-1, 1];
                        sides.sort_by_key(|&k| -g.cols(k));
                        let mut found = None;
                        for k in sides {
                            if skip == k && distance < 200.
                                || g.cell(k).canopy < 0.32
                                    && g.wide[usize::from(k > 0)] < 0.15
                                    && g.cols(k) < 20
                            {
                                continue;
                            }
                            self.turn(h, &mut yaw, k)?;
                            if let Some(f) = h.capture() {
                                let peek = self.masks(f.bgr()).observe(false);
                                if peek.cell(0).road
                                    || peek.view.ahead >= 400
                                    || peek.view.behind >= 1200
                                {
                                    found = Some(k);
                                    break;
                                }
                            }
                            self.turn(h, &mut yaw, -k)?;
                        }
                        let Some(k) = found else { return Ok(()) };
                        skip = k;
                        confirmed = true;
                    }
                    track.turn(skip);
                    distance = 0.;
                    rail = None;
                    ahead = None;
                    probes = 0;
                    probed = 0.;
                    end = 0;
                    blocked = false;
                    known = false;
                    if let Some(f) = h.capture() {
                        self.calibrate(f.bgr(), Some(640.));
                    }
                    stats.steps += 1;
                    stats.corners += 1;
                    continue;
                };
            end = 0;
            match outcome {
                Some(Err(Stop::NoTree)) => continue,
                Some(Err(e)) if e != Stop::Vitality => return Err(e),
                _ => {}
            }
            stats.trees += 1;
            last = stats.steps;
            h.count(stats.trees, "points");
            if let Some(res) = outcome {
                res?;
            }
            if cfg.limit > 0 && stats.trees >= cfg.limit {
                return Ok(());
            }
        }
        Err(Stop::Budget)
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_tiles() {
    let path = std::env::var_os("TREE_ORACLE").unwrap();
    let dir = std::path::Path::new(&path).parent().unwrap();
    for i in 0..18 {
        let img = std::fs::read(dir.join(if i < 4 {
            format!("frame{}.bgr", i + 1)
        } else {
            format!("road{i}.bgr")
        }))
        .unwrap();
        for (j, base) in ["square_stone_tan", "fan_stone_tan"].iter().enumerate() {
            let mut preset = Preset::parse(&serde_json::json!({"tile_preset":base})).unwrap();
            preset.calibrate(&img, None);
            let m = preset.masks(&img);
            let mut diff = [0; 3];
            for (k, mask) in [&m.path, &m.chop, &m.canopy].iter().enumerate() {
                let expected = std::fs::read(dir.join(format!("tile{i}-{j}-{k}.bin"))).unwrap();
                diff[k] = mask
                    .iter()
                    .enumerate()
                    .filter(|&(idx, &v)| (v != 0) != ((expected[idx / 8] >> (idx % 8)) & 1 != 0))
                    .count();
            }
            assert_eq!(diff, [0; 3], "frame {i}, preset {base}");
        }
    }
}
