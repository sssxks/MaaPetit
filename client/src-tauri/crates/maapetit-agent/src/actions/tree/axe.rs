//! The action icon is bright on dark. The radial menu uses the inverse polarity.
use super::super::{
    color_template::Template,
    template::{hsv, Binary},
    vision::Frame,
};
use image::{
    imageops::{resize, FilterType},
    GrayImage,
};
use std::path::Path;

struct Icon {
    bits: Binary,
    w: usize,
    h: usize,
    on: f64,
}

impl Icon {
    fn new(g: &GrayImage) -> Self {
        let (w, h) = (g.width() as usize, g.height() as usize);
        let mut on = 0.;
        let bits = Binary::new(w, h, |x, y| {
            let lit = g.as_raw()[y * w + x] >= 128;
            if lit {
                on += 1.;
            }
            lit
        });
        Self { bits, w, h, on }
    }
    fn found(&self, mask: &Binary, sums: &[u16], stride: usize, cc: f64) -> bool {
        // Even a perfect overlap cannot meet cc outside this range of lit pixels.
        // Solve NCC with shared = min(lit, on) on either side of lit = on.
        let area = (self.w * self.h) as f64;
        let off = area - self.on;
        let min = (area * self.on * cc * cc / (off + self.on * cc * cc)).floor() as u16;
        let max = (area * self.on / (self.on + off * cc * cc)).ceil() as u16;
        mask.find(&self.bits, cc, |x, y| {
            let a = (y - self.h / 2) * stride + x - self.w / 2;
            let b = a + self.h * stride;
            (min..=max).contains(&(sums[b + self.w] + sums[a] - sums[a + self.w] - sums[b]))
        })
        .is_some()
    }
}

pub(super) struct Axe {
    tab: Template,
    action: Vec<Icon>,
    wheel: Vec<GrayImage>,
}

fn scales(path: &Path, scales: &[f64]) -> Option<Vec<GrayImage>> {
    let image = image::open(path).ok()?.into_luma8();
    Some(
        scales
            .iter()
            .map(|&s| {
                resize(
                    &image,
                    (image.width() as f64 * s).round_ties_even() as u32,
                    (image.height() as f64 * s).round_ties_even() as u32,
                    if s > 1. {
                        FilterType::CatmullRom
                    } else {
                        FilterType::Triangle
                    },
                )
            })
            .collect(),
    )
}

impl Axe {
    pub(super) fn load(root: &Path) -> Option<Self> {
        let actions = scales(
            &root.join("exploration/axe_action_icon.png"),
            &[1., 0.95, 0.9, 0.85],
        )?;
        Some(Self {
            tab: Template::load(&root.join("fishing/tool_tab.png"))?,
            action: actions.iter().map(Icon::new).collect(),
            wheel: scales(
                &root.join("exploration/wheel_axe_icon.png"),
                &[1.05, 1., 0.95, 0.90, 0.85],
            )?,
        })
    }
    pub(super) fn visible(&self, f: &Frame<'_>) -> bool {
        self.tab.found(
            f.bgr().as_chunks::<3>().0,
            [1160, 519, 110, 127],
            0.75,
            0.75,
        ) || f.ocr([1160, 519, 110, 127]).is_some_and(|hits| {
            hits.iter()
                .any(|hit| hit.text.to_lowercase().contains("tab"))
        })
    }
    pub(super) fn equipped(&self, f: &Frame<'_>) -> bool {
        self.matches(f.bgr(), 195, 0.62) || (self.visible(f) && self.matches(f.bgr(), 170, 0.80))
    }
    fn matches(&self, bgr: &[u8], floor: u8, cc: f64) -> bool {
        const W: usize = 108;
        const H: usize = 114;
        let p = bgr.as_chunks::<3>().0;
        let mut values = [0; W * H];
        let mut sat = [0; W * H];
        let mut count = 0;
        for y in 0..H {
            for x in 0..W {
                let [b, g, r] = p[(598 + y) * 1280 + 1104 + x].map(i32::from);
                let [_, s, v] = hsv(r, g, b);
                sat[y * W + x] = s;
                values[y * W + x] = v;
                count += usize::from(v >= floor && s <= 60);
            }
        }
        let hit = |floor: u8, ceiling: u8, base: Option<&[u8]>| {
            let mut sums = [0u16; (W + 1) * (H + 1)];
            let mask = Binary::new(W, H, |x, y| {
                let i = y * W + x;
                let lit = values[i] >= floor
                    && sat[i] <= ceiling
                    && base.is_none_or(|bg| values[i].saturating_sub(bg[i]) >= 12);
                let j = y * (W + 1) + x;
                sums[j + W + 2] = sums[j + 1] + sums[j + W + 1] - sums[j] + u16::from(lit);
                lit
            });
            self.action
                .iter()
                .any(|icon| icon.found(&mask, &sums, W + 1, cc))
        };
        if count == W * H && values.iter().all(|&v| v == values[0]) {
            return false;
        }
        if count >= 80 && hit(floor, 60, None) {
            return true;
        }
        if count * 100 < 14 * W * H {
            return false;
        }
        if hit(225, 55, None) {
            return true;
        }
        let base = ellipse(&ellipse(&values, W, 4, false), W, 4, true);
        hit(floor, 65, Some(&base))
    }
    pub(super) fn slot(&self, bgr: &[u8]) -> Option<(i32, i32)> {
        const W: usize = 500;
        const H: usize = 485;
        let p = bgr.as_chunks::<3>().0;
        let values: Vec<u8> = (115..600)
            .flat_map(|y| {
                p[y * 1280 + 390..y * 1280 + 890]
                    .iter()
                    .map(|&[b, g, r]| b.max(g).max(r))
            })
            .collect();
        if values.iter().all(|&v| v >= 135) || values.iter().all(|&v| v < 170) {
            return None;
        }
        let mut mask = ellipse(&values, W, 7, true);
        let mut sums = vec![0u32; (W + 1) * (H + 1)];
        for y in 0..H {
            let mut row = 0;
            for x in 0..W {
                let i = y * W + x;
                mask[i] = u8::from(values[i] < 135 && mask[i] >= 170);
                row += u32::from(mask[i]);
                sums[(y + 1) * (W + 1) + x + 1] = row + sums[y * (W + 1) + x + 1];
            }
        }
        if sums[H * (W + 1) + W] < 120 {
            return None;
        }
        let mut best = 0.62;
        let mut slot = None;
        for tpl in &self.wheel {
            let (w, h) = (tpl.width() as usize, tpl.height() as usize);
            let n = (w * h) as f64;
            let mut sum = 0.;
            let mut sq = 0.;
            let mut ink = Vec::new();
            // Bound the weighted dot in each of 16 disjoint template regions.
            // Flat areas of the wheel can pass the global foreground test.
            const BLOCKS: usize = 4;
            let mut weights = [[0u32; BLOCKS]; BLOCKS];
            for (x, y, v) in tpl.enumerate_pixels() {
                let v = u32::from(v[0]);
                if v > 0 {
                    weights[y as usize * BLOCKS / h][x as usize * BLOCKS / w] += v;
                    ink.push((y as usize * W + x as usize, v));
                }
                sum += f64::from(v);
                sq += f64::from(v * v);
            }
            let mut bounds = Vec::new();
            for (j, row) in weights.iter().enumerate() {
                for (i, &weight) in row.iter().enumerate() {
                    if weight == 0 {
                        continue;
                    }
                    let x = (i * w).div_ceil(BLOCKS);
                    let y = (j * h).div_ceil(BLOCKS);
                    let width = ((i + 1) * w).div_ceil(BLOCKS) - x;
                    let bottom = ((j + 1) * h).div_ceil(BLOCKS);
                    bounds.push((y * (W + 1) + x, bottom * (W + 1) + x, width, weight));
                }
            }
            let var = n * sq - sum * sum;
            for y in 0..=H - h {
                for x in 0..=W - w {
                    let a = y * (W + 1) + x;
                    let b = a + h * (W + 1);
                    let count = f64::from(sums[b + w] + sums[a] - sums[b] - sums[a + w]);
                    let norm = var * count * (n - count);
                    // No overlap can contribute more than 255 per foreground pixel.
                    let bound = n * sum.min(255. * count) - count * sum;
                    if bound * bound <= best * best * norm {
                        continue;
                    }
                    let upper = bounds
                        .iter()
                        .map(|&(top, bottom, width, weight)| {
                            let (i, j) = (a + top, a + bottom);
                            let lit = sums[j + width] + sums[i] - sums[j] - sums[i + width];
                            weight.min(255 * lit)
                        })
                        .sum::<u32>();
                    let bound = n * f64::from(upper) - count * sum;
                    if bound <= 0. || bound * bound <= best * best * norm {
                        continue;
                    }
                    let dot = ink
                        .iter()
                        .map(|&(offset, value)| value * u32::from(mask[y * W + x + offset]))
                        .sum::<u32>();
                    let score = (n * f64::from(dot) - count * sum) / norm.sqrt();
                    if score > best {
                        best = score;
                        slot = Some((390 + (x + w / 2) as i32, 115 + (y + h / 2) as i32));
                    }
                }
            }
        }
        slot
    }
}

pub(super) fn highlighted(bgr: &[u8], (cx, cy): (i32, i32)) -> bool {
    let p = bgr.as_chunks::<3>().0;
    let mut gold = 0;
    for y in cy - 48..cy + 48 {
        for x in cx - 48..cx + 48 {
            let [b, g, r] = p[(y * 1280 + x) as usize].map(i32::from);
            let [h, s, v] = hsv(r, g, b);
            gold += usize::from((14..=36).contains(&h) && s >= 95 && v >= 185);
        }
    }
    gold >= 900
}

// OpenCV's MORPH_ELLIPSE rounds the horizontal radius on each scanline.
pub(super) fn ellipse(input: &[u8], w: usize, r: usize, dilate: bool) -> Vec<u8> {
    let mut out = vec![if dilate { 0 } else { 255 }; input.len()];
    let height = input.len() / w;
    // Reuse the horizontal extrema as the ellipse widens towards its equator.
    fn merge(dst: &mut [u8], src: &[u8], dilate: bool) {
        for (a, &b) in dst.iter_mut().zip(src) {
            *a = if dilate { (*a).max(b) } else { (*a).min(b) };
        }
    }
    let mut row = vec![0; w];
    for (y, src) in input.chunks_exact(w).enumerate() {
        row.copy_from_slice(src);
        let mut dx = 0;
        for dy in (0..=r).rev() {
            let radius = ((r * r - dy * dy) as f64).sqrt().round() as usize;
            while dx < radius.min(w - 1) {
                dx += 1;
                merge(&mut row[dx..], &src[..w - dx], dilate);
                merge(&mut row[..w - dx], &src[dx..], dilate);
            }
            if y >= dy {
                merge(&mut out[(y - dy) * w..][..w], &row, dilate);
            }
            if dy != 0 && y + dy < height {
                merge(&mut out[(y + dy) * w..][..w], &row, dilate);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires local Python TREE_ORACLE replay data"]
    fn replay_hud() {
        let path = std::env::var_os("TREE_ORACLE")
            .expect("set TREE_ORACLE to the blind JSON trace in the replay directory");
        let dir = Path::new(&path).parent().unwrap();
        let root = crate::test_support::resources().join("image");
        let axe = Axe::load(&root).unwrap();
        let pickup = super::super::pickup::Pickup::load(&root.join("exploration")).unwrap();
        type Signals = (bool, Option<(i32, i32)>, bool, bool);
        let cases: Vec<Signals> =
            serde_json::from_slice(&std::fs::read(dir.join("vision.json")).unwrap()).unwrap();
        let mut times = [std::time::Duration::ZERO; 4];
        for (i, want) in cases.into_iter().enumerate() {
            let bgr = std::fs::read(dir.join(format!("frame{}.bgr", i + 1))).unwrap();
            let mut t = std::time::Instant::now();
            let equipped = axe.matches(&bgr, 195, 0.62);
            times[0] += t.elapsed();
            t = std::time::Instant::now();
            let slot = axe.slot(&bgr);
            times[1] += t.elapsed();
            t = std::time::Instant::now();
            let highlight = highlighted(&bgr, (784, 444));
            times[2] += t.elapsed();
            t = std::time::Instant::now();
            let pick = pickup
                .locate(bgr.as_chunks::<3>().0)
                .is_some_and(|(_, bare)| bare);
            times[3] += t.elapsed();
            assert_eq!((equipped, slot, highlight, pick), want, "frame {}", i + 1);
        }
        eprintln!("axe, wheel, highlight, pickup: {times:?}");
    }
}
