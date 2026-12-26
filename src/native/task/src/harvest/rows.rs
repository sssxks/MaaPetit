use super::{Badge, Observation, QUANTITY, Resident, radiant_line};

#[derive(Clone, Copy)]
pub struct Hit<'a> {
    pub text: &'a str,
    pub score: f64,
    pub rect: [i32; 4],
}

impl Hit<'_> {
    fn x(self) -> i64 {
        i64::from(self.rect[0])
    }
    fn y(self) -> i64 {
        i64::from(self.rect[1])
    }
    fn cx(self) -> i64 {
        self.x() * 2 + i64::from(self.rect[2])
    }
    fn cy(self) -> i64 {
        self.y() * 2 + i64::from(self.rect[3])
    }
    fn height(self) -> i32 {
        self.rect[3]
    }
    fn fallback(self, [_, _, w, h]: [i32; 4]) -> bool {
        self.rect[2].abs_diff(w) <= 4 && self.height().abs_diff(h) <= 4 && self.height() >= 44
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Slot {
    pub friend: bool,
    pub badge: Badge,
}

#[derive(Default)]
pub struct Rows<'a> {
    pub observations: Vec<Observation<'a>>,
    pub bottom_raw: String,
    pub bottom_index: Option<usize>,
}

const SPLIT: i64 = 382;
// Keep half-pixel centers for friend attribution. Item clustering instead
// uses integer centers, including at the boundary between slots.
fn friend(hits: &[Hit], roi: [i32; 4], slot: usize, min: f64) -> bool {
    let [x, y, w, h] = roi.map(i64::from);
    let (low, high, cy) = if slot == 0 {
        (y, SPLIT, 355)
    } else {
        (SPLIT, 460.max(y + h + 1), 411)
    };
    let inside =
        |p: &&Hit| (2 * x..=2 * (x + w)).contains(&p.cx()) && (low * 2..high * 2).contains(&p.cy());
    let mut mains = hits.iter().filter(inside).filter(|m| {
        m.score >= min
            && (10..=34).contains(&m.height())
            && m.x() <= x + 48
            && (-32..=2).contains(&(m.cy() - 2 * cy))
    });
    mains.any(|m| {
        hits.iter().filter(inside).any(|s| {
            s.score >= 0.35
                && (7..=24).contains(&s.height())
                && s.x() <= x + 60
                && s.y() >= cy - 2
                && (8..=48).contains(&(s.cy() - 2 * cy))
                && (24..=56).contains(&(s.cy() - m.cy()))
                && s.x().abs_diff(m.x()) <= 36
                && s.height() <= m.height() + 4
                && !QUANTITY.find(s.text).is_some_and(|q| q.start() == 0)
                && !radiant_line(s.text)
        })
    })
}

fn filtered<'a>(hits: &[Hit<'a>], roi: [i32; 4]) -> Vec<Hit<'a>> {
    hits.iter()
        .filter_map(|p| {
            let text = super::trim_ocr(p.text);
            (!text.is_empty() && !p.fallback(roi)).then_some(Hit { text, ..*p })
        })
        .collect()
}

impl<'a> Resident<'a> {
    pub fn rows(&self, hits: &[Hit], roi: [i32; 4], min: f64, slots: [Slot; 2]) -> Rows<'a> {
        let [x, y, w, h] = roi.map(i64::from);
        let hits = filtered(hits, roi);
        let mut groups: [Vec<Vec<Hit>>; 2] = Default::default();
        for &p in &hits {
            let cy = p.cy().div_euclid(2);
            if p.score < min
                || !(x..=x + w).contains(&p.cx().div_euclid(2))
                || !(y..=y + h).contains(&cy)
            {
                continue;
            }
            let lines = &mut groups[usize::from(cy >= SPLIT)];
            if let Some(line) = lines
                .iter_mut()
                .find(|l| l[0].cy().div_euclid(2).abs_diff(cy) <= 10)
            {
                line.push(p);
            } else {
                lines.push(vec![p]);
            }
        }
        let mut rows = Rows::default();
        for (index, mut lines) in groups.into_iter().enumerate() {
            let slot = slots[index];
            let other = slot.friend || friend(&hits, roi, index, min);
            if other && index == 0 {
                continue;
            }
            let mean = |line: &Vec<Hit>| {
                line.iter()
                    .map(|p| p.cy().div_euclid(2) as f64)
                    .sum::<f64>()
                    / line.len() as f64
            };
            lines.sort_by(|a, b| mean(a).total_cmp(&mean(b)));
            if other {
                rows.bottom_raw = "__friend__:".into();
            }
            for mut line in lines {
                line.sort_by_key(|p| p.x());
                let parts: Vec<_> = line.iter().map(|p| p.text).collect();
                let joined = parts.concat();
                if other {
                    rows.bottom_raw.push_str(&joined);
                    break;
                }
                let observation = self.row(&parts, &joined, slot.badge);
                if index == 1 {
                    rows.bottom_raw = joined;
                    if observation.is_some() {
                        rows.bottom_index = Some(rows.observations.len());
                    }
                }
                rows.observations.extend(observation);
            }
        }
        rows
    }

    pub fn dialogue_hits(&self, hits: &[Hit], roi: [i32; 4], min: f64) -> Option<Observation<'a>> {
        let mut parts = filtered(hits, roi);
        parts.retain(|h| h.score.partial_cmp(&min) != Some(std::cmp::Ordering::Less));
        parts.sort_by_key(|p| (p.cy(), p.x()));
        let mut row = 0;
        let mut sum = 0.;
        let mut height = i32::MAX;
        for i in 0..parts.len() {
            let p = parts[i];
            let h = p.height().max(12);
            let tolerance = 14f64.max(0.6 * f64::from(h.min(height)));
            if i > row && (p.cy() as f64 - sum / (i - row) as f64).abs() > 2. * tolerance {
                parts[row..i].sort_by_key(|p| p.x());
                row = i;
                sum = 0.;
                height = i32::MAX;
            }
            sum += p.cy() as f64;
            height = height.min(h);
        }
        parts[row..].sort_by_key(|p| p.x());
        self.dialogue(&parts.iter().map(|p| p.text).collect::<Vec<_>>())
    }
}

fn native_center(p: Hit, [x, y, w, h]: [i32; 4]) -> Option<i64> {
    let cx = p.x() + i64::from(p.rect[2] / 2);
    let cy = p.y() + i64::from(p.height() / 2);
    ((0..i64::from(w)).contains(&(cx - i64::from(x)))
        && (0..i64::from(h)).contains(&(cy - i64::from(y))))
    .then_some(cy)
}

/// Native OCR reports at most one item per badge. Keep the leftmost
/// confident baseline and reject extra lines near the badge in co-op.
pub fn desktop_lines(hits: &[Hit], roi: [i32; 4]) -> [Option<(String, bool)>; 2] {
    let mut slots: [Vec<_>; 2] = Default::default();
    for &p in hits {
        if p.height() < 44
            && p.score >= 0.35
            && !p.text.trim().is_empty()
            && let Some(y) = native_center(p, roi)
        {
            slots[usize::from(y >= SPLIT)].push((p, y));
        }
    }
    slots.map(|mut parts| {
        parts.sort_by_key(|(p, _)| p.x());
        let (_, y) = *parts.iter().find(|(p, _)| p.score >= 0.72)?;
        let mut friend = false;
        let mut line = Vec::new();
        for (p, cy) in parts {
            if cy.abs_diff(y) > 10 {
                friend |= p.x() < 130;
            } else if p.score >= 0.72 {
                line.push(p.text.trim());
            }
        }
        Some((line.join(" "), friend))
    })
}

pub fn desktop_dialogue(hits: &[Hit], roi: [i32; 4]) -> String {
    let mut parts: Vec<_> = hits
        .iter()
        .filter(|p| p.score >= 0.65 && p.height() < 90)
        .filter_map(|p| Some((native_center(*p, roi)? / 12, p.x(), p.text)))
        .collect();
    parts.sort_by_key(|p| (p.0, p.1));
    parts.iter().map(|p| p.2).collect::<Vec<_>>().join(" ")
}
