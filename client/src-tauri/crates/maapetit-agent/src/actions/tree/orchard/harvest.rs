use super::super::{
    super::vision::Frame,
    food::{correlation, gray},
};
use super::*;
use std::collections::{BTreeMap, HashSet};
pub(super) type Items = BTreeMap<String, u32>;
fn add(total: &mut Items, items: &Items) {
    for (name, n) in items {
        *total.entry(name.clone()).or_default() += n;
    }
}

pub(super) struct Attempt {
    pub tree: Tree,
    pub at: Point,
    pub reserved: i32,
    pub levels: Vec<i32>,
    direct: Items,
    recovered: Items,
}
impl Attempt {
    pub fn cost(&self) -> Option<i32> {
        let cost = self.levels.first()? - self.levels.last()?;
        ((1..=self.reserved).contains(&cost) && self.levels.windows(2).all(|p| p[0] >= p[1]))
            .then_some(cost)
    }
    pub fn wood(&self) -> u32 {
        self.direct.values().chain(self.recovered.values()).sum()
    }
    pub fn status(&self) -> &'static str {
        match self.cost() {
            None => "unconfirmed",
            Some(_) if self.wood() == 0 => "no_receipt",
            Some(3) => "verified",
            _ => "partial",
        }
    }
    pub fn confirmed(&self) -> bool {
        self.cost().is_some() && self.wood() > 0
    }
    fn snapshot(&self) -> Value {
        json!({"name":self.tree.name(),"center":self.tree.center.coords(),"position":self.at.coords(),"side":self.tree.side,"reserved":self.reserved,"stamina":self.levels,"observed_cost":self.cost(),"status":self.status(),"hit":self.cost().is_some(),"confirmed":self.confirmed(),"direct":self.direct,"recovered":self.recovered})
    }
}
#[derive(Default)]
pub(super) struct Book {
    pub attempts: Vec<Attempt>,
    pub total: Items,
}
impl Book {
    pub fn begin(&mut self, tree: Tree, at: Point) -> Result<usize> {
        if self
            .attempts
            .iter()
            .any(|a| a.tree.index == tree.index || a.tree.center.dist(tree.center) < 12.)
        {
            return Err("林区任务出现重复树位");
        }
        self.attempts.push(Attempt {
            tree,
            at,
            reserved: 0,
            levels: Vec::new(),
            direct: Items::new(),
            recovered: Items::new(),
        });
        Ok(self.attempts.len() - 1)
    }
    pub fn receive(&mut self, items: &Items, current: Option<usize>, recovery: bool) -> Result {
        if let Some(i) = current {
            if i + 1 != self.attempts.len() {
                return Err("拾取记录与当前树位不符");
            }
            let a = &mut self.attempts[i];
            if a.cost().is_some() {
                add(
                    if recovery {
                        &mut a.recovered
                    } else {
                        &mut a.direct
                    },
                    items,
                );
            }
        }
        add(&mut self.total, items);
        Ok(())
    }
    pub fn count(&self) -> u32 {
        self.attempts.iter().filter(|a| a.confirmed()).count() as u32
    }
    pub fn snapshot(&self, day: &str, token: &str) -> Value {
        let mut confirmed = BTreeMap::new();
        let mut unconfirmed = Vec::new();
        let mut rest = self.total.clone();
        for a in &self.attempts {
            if a.confirmed() {
                let mut items = a.direct.clone();
                add(&mut items, &a.recovered);
                for (k, v) in &items {
                    if let Some(n) = rest.get_mut(k) {
                        *n = n.saturating_sub(*v);
                    }
                }
                confirmed.insert(a.tree.name(), items);
            } else if a.reserved > 0 {
                unconfirmed.push(a.tree.name());
            }
        }
        rest.retain(|_, n| *n > 0);
        json!({"map":token,"day":day,"confirmed":confirmed,"unconfirmed":unconfirmed,"total_wood":self.total.values().sum::<u32>(),"by_item":self.total,"unassigned":rest,"attempts":self.attempts.iter().map(Attempt::snapshot).collect::<Vec<_>>()})
    }
}
pub(super) struct Catalog {
    names: HashSet<String>,
    pattern: regex::Regex,
}
impl Catalog {
    pub fn load() -> Result<Self> {
        let err = "物价表中的木材条目不完整，无法核实收获";
        let data: Value = serde_json::from_slice(
            &fs::read("resource/data/material_prices.json").map_err(|_| err)?,
        )
        .map_err(|_| err)?;
        let names: HashSet<_> = data["items"]
            .as_array()
            .ok_or(err)?
            .iter()
            .filter(|v| {
                v["category"] == "material"
                    && matches!(
                        v["id"].as_u64(),
                        Some(30104 | 30106 | 30107 | 30108 | 30111 | 30112 | 30113 | 30115)
                    )
            })
            .filter_map(|v| v["name"].as_str().map(str::to_owned))
            .collect();
        if names.len() != 8 {
            return Err(err);
        }
        Ok(Self {
            names,
            pattern: regex::Regex::new("^([一-鿿]+)(?:[×xX*]([1-9][0-9]?))?$").unwrap(),
        })
    }
    pub fn read(&self, f: &Frame<'_>) -> Page {
        let mut rows = Items::new();
        let mut active = [false; 2];
        for h in f.ocr([0, 352, 310, 192]).into_iter().flatten() {
            let rect = h.rect;
            let cy = rect.y as f64 + rect.height as f64 / 2.;
            if h.score < 0.85
                || !(48..=88).contains(&rect.x)
                || !(10..=39).contains(&rect.height)
                || (cy - 413.).abs().min((cy - 464.).abs()) >= 10.
            {
                continue;
            }
            let text = h.text.split_whitespace().collect::<String>();
            let Some(c) = self.pattern.captures(&text) else {
                continue;
            };
            if self.names.contains(&c[1]) {
                active[usize::from(cy > 438.)] = true;
                *rows.entry(c[1].to_owned()).or_default() +=
                    c.get(2).and_then(|n| n.as_str().parse().ok()).unwrap_or(1);
            }
        }
        let mut strip = vec![0; 140 * 109];
        for (y, row) in strip.chunks_exact_mut(140).enumerate() {
            if !rows.is_empty() && !active[usize::from(y >= 51)] {
                continue;
            }
            let i = 3 * ((386 + y) * 1280 + 38);
            for (v, p) in row.iter_mut().zip(f.bgr()[i..].chunks_exact(3)) {
                *v = gray([p[0], p[1], p[2]]);
            }
        }
        Page { rows, strip }
    }
}
pub(super) struct Page {
    pub rows: Items,
    strip: Vec<u8>,
}
fn left(a: &[u8], b: &[u8]) -> bool {
    let patch = |s: &[u8], x: usize, y: usize| {
        let mut data = Vec::with_capacity(882);
        for j in y..y + 21 {
            data.extend_from_slice(&s[j * 140 + x..j * 140 + x + 42]);
        }
        data
    };
    let mut found = false;
    for y in [27, 78] {
        let p = patch(a, 33, y - 10);
        if p.iter().filter(|&&x| x > 170).count() < 50 {
            continue;
        }
        found = true;
        for j in y - 14..=y - 6 {
            for i in 29..=37 {
                if correlation(&p, &patch(b, i, j)) >= 0.52 {
                    return false;
                }
            }
        }
    }
    found
}
pub(super) struct Receipts {
    previous: Items,
    credited: Items,
    anchor: Option<Vec<u8>>,
    blank: u32,
}
impl Receipts {
    pub fn new(page: Page) -> Self {
        Self {
            anchor: (!page.rows.is_empty()).then_some(page.strip),
            previous: page.rows.clone(),
            credited: page.rows,
            blank: 0,
        }
    }
    pub fn observe(&mut self, page: Page) -> Items {
        if page.rows.is_empty() {
            self.blank += 1;
            if self.anchor.as_ref().is_some_and(|a| left(a, &page.strip)) {
                self.credited.clear();
                self.anchor = None;
            }
        } else {
            self.blank = 0;
            self.anchor = Some(page.strip);
        }
        let mut added = Items::new();
        for (k, &n) in &page.rows {
            let stable = n.min(self.previous.get(k).copied().unwrap_or(0));
            let old = self.credited.entry(k.clone()).or_default();
            if stable > *old {
                added.insert(k.clone(), stable - *old);
                *old = stable;
            }
        }
        self.previous = page.rows;
        added
    }
    pub fn settled(&self, time: f64) -> bool {
        time >= 4.25 && self.blank >= 3 && self.anchor.is_none()
    }
}
