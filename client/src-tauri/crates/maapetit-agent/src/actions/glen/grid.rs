//! Inventory geometry at the native agent's canonical 1280 × 720 resolution.
use super::super::{
    color_template::{Pixels, Template},
    template::hsv,
};
use std::sync::LazyLock;

pub(super) type Region = [usize; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Slot {
    pub x: usize,
    pub y: usize,
}

pub(super) fn patch(pixels: &Pixels, [x, y, w, h]: Region) -> impl Iterator<Item = [u8; 3]> + '_ {
    pixels
        .as_chunks::<1280>()
        .0
        .iter()
        .skip(y)
        .take(h)
        .flat_map(move |row| row[x..x + w].iter().copied())
}
pub(super) fn colors(pixels: &Pixels, roi: Region) -> impl Iterator<Item = [u8; 3]> + '_ {
    patch(pixels, roi).map(|[b, g, r]| hsv(r.into(), g.into(), b.into()))
}

fn beige([b, g, r]: [u8; 3]) -> i32 {
    (i32::from(b) - 207).pow(2) + (i32::from(g) - 224).pow(2) + (i32::from(r) - 232).pow(2)
}

pub(super) fn bubble(pixels: &Pixels) -> bool {
    patch(pixels, [650, 290, 160, 90])
        .filter(|&p| beige(p) < 35 * 35)
        .count()
        >= 160 * 90 * 7 / 10
}

impl Slot {
    pub fn warning(self, pixels: &Pixels, warn: &Template) -> bool {
        warn.correlates(pixels, [self.x - 38, self.y + 2, 34, 32], 0.72)
    }
    pub fn selected(self, pixels: &Pixels) -> bool {
        colors(pixels, [self.x + 2, self.y - 38, 30, 28])
            .filter(|&[h, s, v]| !(15..170).contains(&h) && s >= 135 && v >= 160)
            .nth(34)
            .is_some()
            && colors(pixels, [self.x - 26, self.y - 38, 36, 26])
                .filter(|&[_, _, v]| v < 75)
                .nth(44)
                .is_some()
    }
    pub fn stack(self) -> Region {
        [self.x + 2, self.y + 8, 34, 26]
    }
    pub fn single(self, pixels: &Pixels) -> bool {
        // No outlined digit can be present without dark strokes.
        !colors(pixels, [self.x + 8, self.y + 12, 24, 20]).any(|[_, _, v]| v <= 135)
    }
}

// Horizontal chords of a radius-27 disk and its 31..35 comparison ring.
// A row prefix sum makes each chord independent of the number of pixels in it.
struct Disk {
    chords: Vec<(usize, usize, usize)>,
    area: i32,
}
impl Disk {
    fn new(radius: usize) -> Self {
        let mut area = 0;
        let mut chords = vec![];
        for dy in 0usize..=70 {
            let Some(d) = radius.checked_sub(dy.abs_diff(35).pow(2)) else {
                continue;
            };
            let half = d.isqrt();
            area += 2 * half as i32 + 1;
            chords.push((dy, 35 - half, 36 + half));
        }
        Self { chords, area }
    }
    fn sum(&self, rows: &[[i32; 386]], x: usize, y: usize) -> i32 {
        self.chords
            .iter()
            .map(|&(dy, l, r)| {
                let row = &rows[y + dy - 35];
                row[x + r - 880] - row[x + l - 880]
            })
            .sum()
    }
}

pub(super) fn rows(pixels: &Pixels) -> Vec<Vec<Slot>> {
    static DISKS: LazyLock<[Disk; 3]> = LazyLock::new(|| {
        [
            Disk::new(27 * 27),
            Disk::new(31 * 31 - 1),
            Disk::new(35 * 35),
        ]
    });
    let [core, hole, outer] = &*DISKS;
    let mut sums = vec![[0; 386]; 651];
    for (y, line) in sums.iter_mut().enumerate().take(645).skip(35) {
        for col in 0..385 {
            line[col + 1] = line[col]
                + i32::from(
                    (35..350).contains(&col) && beige(pixels[y * 1280 + 845 + col]) > 22 * 22,
                );
        }
    }
    let score = |x, y| {
        core.sum(&sums, x, y) as f32 / core.area as f32
            - (outer.sum(&sums, x, y) - hole.sum(&sums, x, y)) as f32
                / (outer.area - hole.area) as f32
    };
    let mut candidates = vec![];
    for y in (55..=615).step_by(3) {
        for x in (895..=1175).step_by(3) {
            let value = score(x, y);
            if value > 0.28 {
                candidates.push((value, Slot { x, y }));
            }
        }
    }
    candidates.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut slots = Vec::<Slot>::new();
    for (_, candidate) in candidates {
        if slots
            .iter()
            .any(|s| s.x.abs_diff(candidate.x) < 42 && s.y.abs_diff(candidate.y) < 42)
        {
            continue;
        }
        let mut best = 0.30;
        let mut found = None;
        for y in (candidate.y - 3).max(55)..=(candidate.y + 3).min(615) {
            for x in (candidate.x - 3).max(895)..=(candidate.x + 3).min(1175) {
                let value = score(x, y);
                if value > best {
                    best = value;
                    found = Some(Slot { x, y });
                }
            }
        }
        if let Some(slot) = found {
            slots.push(slot);
        }
    }
    slots.sort_by_key(|s| s.y);
    let mut rows: Vec<Vec<Slot>> = vec![];
    for slot in slots {
        if let Some(row) = rows.last_mut().filter(|r| r[0].y.abs_diff(slot.y) <= 30) {
            row.push(slot);
        } else {
            rows.push(vec![slot]);
        }
    }
    for row in &mut rows {
        row.sort_by_key(|s| s.x);
    }
    rows
}

pub(super) fn fingerprint(pixels: &Pixels, region: Region) -> Vec<u8> {
    patch(pixels, region)
        .step_by(4)
        .map(|[b, g, r]| ((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29) >> 8) as u8)
        .collect()
}
pub(super) fn similar(a: &[u8], b: &[u8], threshold: f32) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .map(|(l, r)| usize::from(l.abs_diff(*r)))
            .sum::<usize>() as f32
            <= a.len() as f32 * threshold
}
