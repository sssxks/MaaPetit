use super::{
    cv::{Cv, AREA, LINEAR},
    pixels::{bounds, Pixels},
    preview::Pyramid,
    round, Card, Item, Modal, ITEMS,
};
use std::{cell::OnceCell, collections::HashMap, path::Path};

struct Icon {
    bgr: Vec<u8>,
    alpha: Vec<u8>,
    w: usize,
    h: usize,
    resized: HashMap<(usize, usize, i32), Vec<u8>>,
    preview: OnceCell<Pyramid>,
}
impl Icon {
    fn load(root: &Path, item: Item) -> Option<Self> {
        let img =
            image::open(root.join(format!("exploration/shop_{}_icon.png", item.key()))).ok()?;
        let img = img.as_rgba8()?;
        let (w, h) = (img.width() as usize, img.height() as usize);
        if !(1..=512).contains(&w) || !(1..=512).contains(&h) {
            return None;
        }
        let bgr = img.pixels().flat_map(|p| [p[2], p[1], p[0]]).collect();
        let alpha = img.pixels().map(|p| p[3]).collect();
        Some(Self {
            bgr,
            alpha,
            w,
            h,
            resized: HashMap::new(),
            preview: OnceCell::new(),
        })
    }
    fn score(&mut self, cv: &Cv, data: &[u8], w: usize, scales: &[f64]) -> Candidate {
        let mut best = Candidate::default();
        for &s in scales {
            let (tw, th) = size(self.w, self.h, s);
            if tw >= w || th >= data.len() / 3 / w {
                continue;
            }
            let method = interpolation(s);
            let tpl = self
                .resized
                .entry((tw, th, method))
                .or_insert_with(|| cv.resize(&self.bgr, self.w, 3, (tw, th), method));
            let (score, x, y) = cv.best(data, w, tpl, tw, 3);
            if score > best.score {
                best = Candidate {
                    score,
                    x: (x + tw / 2) as i32,
                    y: (y + th / 2) as i32,
                    dx: (tw / 2) as i32,
                    dy: (th / 2) as i32,
                }
            }
        }
        best
    }
}
pub(super) fn size(w: usize, h: usize, s: f64) -> (usize, usize) {
    (
        round(w as f64 * s).max(12) as usize,
        round(h as f64 * s).max(12) as usize,
    )
}
pub(super) fn interpolation(scale: f64) -> i32 {
    if scale < 1. {
        AREA
    } else {
        LINEAR
    }
}

struct Candidate {
    score: f64,
    x: i32,
    y: i32,
    dx: i32,
    dy: i32,
}
impl Default for Candidate {
    fn default() -> Self {
        Self {
            score: -1.,
            x: 0,
            y: 0,
            dx: 0,
            dy: 0,
        }
    }
}

pub(super) struct Icons {
    pub cv: std::rc::Rc<Cv>,
    icons: [Icon; 3],
    grid_miss: Option<(Item, Vec<u8>)>,
}
impl Icons {
    pub fn load(root: &Path) -> Option<Self> {
        Some(Self {
            cv: std::rc::Rc::new(Cv::load()?),
            grid_miss: None,
            icons: [
                Icon::load(root, Item::Meat)?,
                Icon::load(root, Item::Egg)?,
                Icon::load(root, Item::Milk)?,
            ],
        })
    }
    fn score(&mut self, k: Item, data: &[u8], width: i32, scales: &[f64]) -> Candidate {
        self.icons[k as usize].score(&self.cv, data, width as usize, scales)
    }
    fn distinct(&mut self, k: Item, score: f64, data: &[u8], width: i32, scales: &[f64]) -> bool {
        ITEMS
            .into_iter()
            .filter(|&o| o != k)
            .all(|o| score - self.score(o, data, width, scales).score >= 0.15)
    }
    pub fn card(&mut self, f: &Pixels, k: Item) -> Option<Card> {
        let footers = f.footers();
        let mut widths: Vec<_> = footers.iter().map(|r| r[2]).collect();
        widths.sort_unstable();
        let n = widths.len();
        let median = if n == 0 {
            150.4
        } else {
            (widths[n / 2] + widths[(n - 1) / 2]) as f64 / 2.
        };
        let mut best = None;
        for [x, y, w, _] in footers {
            let eff = (w as f64).min(1.06 * median);
            let l = x + round(0.05 * eff);
            let t = (y - round(0.95 * eff)).max(0);
            let roi = bounds(
                l,
                t,
                (l + 16).max(x + round(0.95 * eff)),
                (t + 16).max(y - round(0.14 * eff)),
            );
            if roi[2] < 40 || roi[3] < 40 {
                continue;
            }
            let data = f.crop(roi);
            let base = eff / 150.4;
            let scales = [0.88 * base, 0.95 * base, base, 1.08 * base];
            let score = self.score(k, &data, roi[2], &scales).score;
            if score >= 0.76
                && best.is_none_or(|c: Card| score > c.score)
                && self.distinct(k, score, &data, roi[2], &scales)
            {
                best = Some(Card {
                    score,
                    center: (x + round(eff) / 2, (t + y) / 2),
                    dim: f.mean(roi) < 162.,
                });
            }
        }
        if best.is_some() {
            return best;
        }
        // A highlighted border can merge a footer with the background.
        let grid = bounds(77, 72, 1229, 662);
        // Rechecks still inspect every footer on a fresh capture. Only skip a
        // failed full-grid search if every input byte and the target agree.
        if self.grid_miss.as_ref().is_some_and(|(item, previous)| {
            *item == k && f.rows(grid).eq(previous.chunks_exact(grid[2] as usize * 3))
        }) {
            return None;
        }
        let data = f.crop(grid);
        let hit = self.score(k, &data, grid[2], &[0.80, 0.90, 1., 1.10, 1.25]);
        if hit.score < 0.76 {
            self.grid_miss = Some((k, data));
            return None;
        }
        let (x, y) = (grid[0] + hit.x, grid[1] + hit.y);
        let patch = bounds(
            (x - hit.dx - 8).max(grid[0]),
            (y - hit.dy - 8).max(grid[1]),
            (x + hit.dx + 8).min(1229),
            (y + hit.dy + 8).min(662),
        );
        self.distinct(k, hit.score, &f.crop(patch), patch[2], &[0.95, 1., 1.05])
            .then(|| Card {
                score: hit.score,
                center: (x, y),
                dim: f.mean(patch) < 162.,
            })
    }
    pub fn preview(&self, f: &Pixels, m: Modal, k: Item) -> bool {
        let roi = m.preview();
        let data = f.crop(roi);
        let score = |key: Item| {
            let i = &self.icons[key as usize];
            i.preview
                .get_or_init(|| Pyramid::new(&self.cv, &i.bgr, &i.alpha, i.w, i.h))
                .score(&self.cv, &data, roi[2] as usize, roi[3] as usize)
        };
        let target = score(k);
        target >= 0.72
            && ITEMS
                .into_iter()
                .all(|o| o == k || target - score(o) >= 0.08)
    }
}
