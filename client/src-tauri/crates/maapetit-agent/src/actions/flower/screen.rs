//! Construction uses BGR pixels in the 1280×720 reference view.
use super::{
    assets::{Assets, Icon},
    Result,
};
use image::{imageops, RgbImage};
use petit_flower::{Bounds, Frame, Point};

pub(super) struct Screen(pub RgbImage);

impl Frame for Screen {
    fn size(&self) -> (usize, usize) {
        (1280, 720)
    }
    fn bgr(&self, x: usize, y: usize) -> [u8; 3] {
        self.0[(x as u32, y as u32)].0
    }
}

impl Screen {
    pub fn capture(frame: &super::super::vision::Frame<'_>) -> Result<Self> {
        let (w, h) = (frame.width() as u32, frame.height() as u32);
        if ((w as f64 / h as f64) / (16. / 9.) - 1.).abs() > 0.04 {
            return Err("请切换至 16:9 游戏窗口后重试。".into());
        }
        let raw = RgbImage::from_raw(w, h, frame.bgr().to_vec()).ok_or("截图尺寸异常。")?;
        Ok(Self(if (w, h) == (1280, 720) {
            raw
        } else {
            imageops::resize(&raw, 1280, 720, imageops::FilterType::Triangle)
        }))
    }
}

fn gray([b, g, r]: [u8; 3]) -> u8 {
    ((3735 * u32::from(b) + 19235 * u32::from(g) + 9798 * u32::from(r) + 16384) >> 15) as u8
}

fn yellow([b, g, r]: [u8; 3]) -> bool {
    (50..=170).contains(&b) && g >= 170 && r >= 185 && g.saturating_sub(b) >= 60 && r >= g
}

fn mask(
    screen: &Screen,
    (x, y, w, h): (usize, usize, usize, usize),
    test: impl Fn([u8; 3]) -> bool,
) -> Vec<bool> {
    let mut out = Vec::with_capacity(w * h);
    for r in y..y + h {
        for c in x..x + w {
            out.push(test(screen.bgr(c, r)));
        }
    }
    out
}

// Normalized, mean-subtracted template correlation. Full-color icons have a
// separate mean per channel. Reject low-contrast flat regions.
pub(super) fn correlation<const C: usize>(
    sample: impl Iterator<Item = ([u8; C], [u8; C])>,
) -> Option<f64> {
    let (mut a, mut b) = ([0i64; C], [0i64; C]);
    let (mut aa, mut bb, mut ab, mut n) = (0i64, 0i64, 0i64, 0i64);
    for (lhs, rhs) in sample {
        for i in 0..C {
            let (l, r) = (i64::from(lhs[i]), i64::from(rhs[i]));
            a[i] += l;
            b[i] += r;
            aa += l * l;
            bb += r * r;
            ab += l * r;
        }
        n += 1;
    }
    let dot = |x: [i64; C], y: [i64; C]| x.iter().zip(y).map(|(l, r)| l * r).sum::<i64>();
    let norm = ((n * aa - dot(a, a)) as f64 * (n * bb - dot(b, b)) as f64).sqrt();
    (norm > 0.).then(|| (n * ab - dot(a, b)) as f64 / norm)
}

impl Icon {
    fn locate<const C: usize>(
        &self,
        screen: &Screen,
        area: Bounds,
        convert: impl Fn([u8; 3]) -> [u8; C],
    ) -> Option<Point> {
        let last_x = area.x + area.width.checked_sub(self.width)?;
        let last_y = area.y + area.height.checked_sub(self.height)?;
        let (template, rest) = self.pixels.as_chunks::<C>();
        if !rest.is_empty() || template.len() != self.width * self.height {
            return None;
        }
        let samples = template.len();
        let mut best = None;
        let mut score = 0.74;
        let source: Vec<_> = (area.y..area.y + area.height)
            .flat_map(|y| (area.x..area.x + area.width).map(move |x| screen.bgr(x, y)))
            .map(convert)
            .collect();
        for y in area.y..=last_y {
            for x in area.x..=last_x {
                let offset = (y - area.y) * area.width + x - area.x;
                let pair = |i: usize| {
                    (
                        source[offset + (i / self.width) * area.width + i % self.width],
                        template[i],
                    )
                };
                let coarse = correlation((0..samples).step_by(samples.div_ceil(100)).map(pair));
                if !coarse.is_some_and(|s| s > 0.35) {
                    continue;
                }
                let Some(s) = correlation((0..samples).map(pair)) else {
                    continue;
                };
                if s >= score {
                    score = s;
                    best = Some(((x + self.width / 2) as i32, (y + self.height / 2) as i32));
                    if s >= 1.0 {
                        return best;
                    }
                }
            }
        }
        best
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Menu {
    Items,
    Plants,
    Flowers,
}

#[derive(Clone, Copy)]
pub(super) enum Button {
    Brush,
    Moon,
    Items,
    Selector,
    Ten,
    Plant,
    Flower,
}

impl Assets {
    pub fn button(&self, frame: &Screen, button: Button) -> Option<Point> {
        let (icon, (x, y, width, height)) = match button {
            Button::Brush | Button::Moon | Button::Items => {
                let icon = match button {
                    Button::Brush => &self.brush,
                    Button::Moon => &self.moon,
                    _ => &self.items,
                };
                return icon.locate(
                    frame,
                    Bounds {
                        x: 0,
                        y: 0,
                        width: 275,
                        height: 110,
                    },
                    |pixel| pixel,
                );
            }
            Button::Plant => (&self.plant, (410, 472, 690, 118)),
            Button::Flower => (&self.flower, (25, 536, 470, 74)),
            Button::Selector => (&self.selector, (1160, 75, 115, 125)),
            Button::Ten => (&self.ten, (1070, 75, 140, 125)),
        };
        let area = Bounds {
            x,
            y,
            width,
            height,
        };
        icon.locate(frame, area, |[b, g, r]| {
            [if b >= 160 && g >= 200 && r >= 210 {
                255
            } else {
                0
            }]
        })
        .or_else(|| {
            icon.locate(frame, area, |p| {
                [if p[0] >= 160 {
                    gray(p).saturating_sub(190)
                } else {
                    0
                }]
            })
        })
    }

    pub fn flowers_open(&self, frame: &Screen) -> bool {
        let mut m = mask(frame, (25, 536, 470, 74), yellow);
        for mut b in petit_flower::components(&mut m, 470) {
            if !(39..=56).contains(&b.width) || !(39..=56).contains(&b.height) {
                continue;
            }
            b.x += 25;
            b.y += 536;
            let lit = mask(frame, (b.x, b.y, b.width, b.height), yellow)
                .into_iter()
                .filter(|v| *v)
                .count();
            if lit * 255 > 95 * b.width * b.height
                && self.flower.locate(frame, b, |p| [255 - gray(p)]).is_some()
            {
                return true;
            }
        }
        false
    }

    pub fn menu(&self, frame: &Screen) -> Option<Menu> {
        let (x, y) = self.button(frame, Button::Plant)?;
        self.button(frame, Button::Selector)?;
        let line = mask(frame, (x as usize - 13, y as usize + 14, 26, 9), yellow);
        if line.into_iter().filter(|v| *v).count() * 255 < 65 * 26 * 9 {
            return Some(Menu::Items);
        }
        if self.flowers_open(frame) {
            return Some(Menu::Flowers);
        }
        self.button(frame, Button::Flower).map(|_| Menu::Plants)
    }

    pub fn check_bar(&self, frame: &Screen) -> Result<()> {
        if self.flowers_open(frame) && self.button(frame, Button::Plant).is_some() {
            return Ok(());
        }
        Err("未确认花卉栏，可能有拖放冲突。请检查游戏画面。".into())
    }
}

impl Screen {
    pub fn selector_open(&self, (x, y): Point) -> bool {
        let area = mask(
            self,
            (x as usize - 90, y as usize - 10, 80, 20),
            |[b, g, r]| (50..=158).contains(&b) && g >= 185 && r >= 212,
        );
        area.into_iter().filter(|v| *v).count() * 255 > 95 * 80 * 20
    }

    pub fn progress(&self) -> Option<(i32, i32)> {
        let mut m = mask(self, (0, 692, 1280, 23), |[b, g, r]| {
            (110..=135).contains(&b) && (122..=148).contains(&g) && (125..=153).contains(&r)
        });
        for row in m.as_chunks_mut::<1280>().0 {
            for run in row.chunk_by_mut(|a, b| a == b) {
                if run.len() < 35 {
                    run.fill(false);
                }
            }
        }
        let bar = petit_flower::components(&mut m, 1280)
            .into_iter()
            .filter(|b| b.width > 60 && (5..=15).contains(&b.height))
            .max_by_key(|b| b.width)?;
        Some((bar.x as i32, (bar.x + bar.width) as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_label_cannot_make_the_scroll_track_too_tall() {
        let mut frame = Screen(RgbImage::new(1280, 720));
        for y in 699..709 {
            for x in 35..769 {
                frame.0[(x, y)] = image::Rgb([120, 134, 140]);
            }
        }
        for y in 707..716 {
            for x in 763..768 {
                frame.0[(x, y)] = image::Rgb([120, 134, 140]);
            }
        }
        assert_eq!(frame.progress(), Some((35, 769)));
    }

    #[test]
    fn reads_a_selected_flower_glyph_and_rejects_a_plain_yellow_disk() {
        let assets = super::super::assets::fixture();
        let mut frame = Screen(RgbImage::new(1280, 720));
        for y in 540..588 {
            for x in 34..82 {
                frame.0[(x, y)] = image::Rgb([70, 210, 230]);
            }
        }
        assert!(!assets.flowers_open(&frame));
        for (i, v) in assets.flower.pixels.iter().enumerate() {
            if *v > 127 {
                frame.0[((43 + i % 30) as u32, (547 + i / 30) as u32)] = image::Rgb([25; 3]);
            }
        }
        assert!(assets.flowers_open(&frame));
    }
}
