//! Blind walking uses these estimates only for logging. Never request a
//! screenshot during movement or feed a displacement back into a key hold.
use image::GrayImage;
use imageproc::{
    binary_descriptors::brief::{brief, TestPair},
    corners::corners_fast9,
    point::Point,
};
use std::sync::OnceLock;

struct Landmark {
    x: i32,
    y: i32,
    bits: [u128; 2],
}
pub(super) struct Background(Vec<Landmark>);
impl Background {
    pub fn read(frame: &[u8]) -> Option<Self> {
        // Extra margin around the central mask supports the BRIEF descriptor.
        let bytes: Vec<_> = frame
            .as_chunks::<3>()
            .0
            .chunks_exact(1280)
            .skip(100)
            .take(520)
            .flat_map(|row| row[193..1087].iter().copied().map(super::super::food::gray))
            .collect();
        let g = GrayImage::from_raw(894, 520, bytes)?;
        let mut corners = corners_fast9(&g, 12);
        corners.retain(|c| (20..500).contains(&c.y) && matches!(c.x,20..319|575..873));
        if corners.len() > 1400 {
            corners.select_nth_unstable_by(1400, |a, b| b.score.total_cmp(&a.score));
            corners.truncate(1400);
        }
        if corners.is_empty() {
            return Some(Self(Vec::new()));
        }
        let points: Vec<_> = corners.iter().map(|c| Point::new(c.x, c.y)).collect();
        static PAIRS: OnceLock<Vec<TestPair>> = OnceLock::new();
        let tests = PAIRS.get_or_init(|| {
            let mut state = 72u32;
            let mut next = || {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 16) % 31
            };
            (0..256)
                .map(|_| TestPair {
                    p0: Point::new(next(), next()),
                    p1: Point::new(next(), next()),
                })
                .collect()
        });
        let (features, _) = brief(&g, &points, 256, Some(tests)).ok()?;
        Some(Self(
            features
                .into_iter()
                .map(|f| Landmark {
                    x: f.corner.x as i32,
                    y: f.corner.y as i32,
                    bits: [f.bits[0], f.bits[1]],
                })
                .collect(),
        ))
    }
    pub fn shift(&self, other: &Self) -> String {
        if self.0.is_empty() || other.0.len() < 2 {
            return "纹理不足".into();
        }
        let mut pairs = Vec::new();
        for a in &self.0 {
            let (mut best, mut second, mut found) = (257, 257, None);
            for b in &other.0 {
                let d = (a.bits[0] ^ b.bits[0]).count_ones() + (a.bits[1] ^ b.bits[1]).count_ones();
                if d < best {
                    second = best;
                    best = d;
                    found = Some(b);
                } else if d < second {
                    second = d;
                }
            }
            if best * 100 < second * 72 {
                let b = found.unwrap();
                pairs.push((a.x, b.x - a.x, b.y - a.y));
            }
        }
        let total = pairs.len();
        if total < 12 {
            return "匹配不足".into();
        }
        let median = |mut v: Vec<i32>| {
            v.sort_unstable();
            f64::from(v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.
        };
        let shift = |p: &[(i32, i32, i32)]| {
            (
                median(p.iter().map(|v| v.1).collect()),
                median(p.iter().map(|v| v.2).collect()),
            )
        };
        let (x, y) = shift(&pairs);
        pairs.retain(|&(_, dx, dy)| (dx as f64 - x).hypot(dy as f64 - y) <= 8.);
        let count = pairs.len();
        let xs = || pairs.iter().map(|p| p.0);
        if count < 10 || count * 100 < total * 55 || xs().max().unwrap() - xs().min().unwrap() < 320
        {
            return "匹配分散".into();
        }
        let (x, y) = shift(&pairs);
        format!("Δx={x:+.1}, Δy={y:+.1}px ({count}/{total})")
    }
}

#[test]
fn reports_translation_only_for_distributed_matches() {
    let mut first = vec![0; 1280 * 720 * 3];
    let mut second = first.clone();
    let mut seed = 33u32;
    for y in 170..520 {
        for x in [310, 820] {
            for i in 0..120 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let p = 3 * (y * 1280 + x + i);
                let q = p + 3 * (12 * 1280 + 8);
                first[p..p + 3].fill((seed >> 24) as u8);
                second[q..q + 3].fill((seed >> 24) as u8);
            }
        }
    }
    let a = Background::read(&first).unwrap();
    let b = Background::read(&second).unwrap();
    let shift = a.shift(&b);
    assert!(shift.starts_with("Δx=+8.0, Δy=+12.0px"), "{shift}");
    assert_eq!(a.shift(&Background(vec![])), "纹理不足");
}
