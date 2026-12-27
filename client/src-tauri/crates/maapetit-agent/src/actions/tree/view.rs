//! Desktop captures use a 720-pixel short side. The world fills the content
//! area, map landmarks are centered, and map controls stay at the edges.
use image::{
    imageops::{resize, FilterType},
    ImageBuffer, Rgb,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    left: usize,
    top: usize,
    width: usize,
    height: usize,
}

fn dark(p: &[[u8; 3]], stride: usize, x: usize, y: usize, w: usize, h: usize) -> bool {
    let (mut bright, mut total, mut cols, mut dark, mut run, mut longest) = (0, 0, 0, 0, 0, 0);
    for a in (x..x + w).step_by((w / 48).max(1)) {
        let before = bright;
        for b in (y..y + h).step_by((h / 8).max(1)) {
            total += 1;
            bright += usize::from(p[b * stride + a].iter().any(|&c| c > 16));
        }
        cols += 1;
        if bright == before {
            dark += 1;
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    bright <= total / 100 || dark * 10 >= cols * 7 && longest * 3 >= cols
}

impl View {
    pub const STANDARD: Self = Self {
        left: 0,
        top: 0,
        width: 1280,
        height: 720,
    };
    pub fn parse(data: &[u8], w: usize, h: usize) -> Option<Self> {
        if h != 720 || w < 720 || data.len() != w * h * 3 {
            return None;
        }
        if w == 1280 {
            return Some(Self::STANDARD);
        }
        let p = data.as_chunks::<3>().0;
        let known = |width: usize| matches!(width as f64/1280.,0.86..=0.94|0.96..=1.04);
        let mut view = Self {
            width: w,
            ..Self::STANDARD
        };
        let step = w / 160;
        let min = (w as f64 / 160.).round_ties_even().max(8.) as usize;
        let edge = |right: bool| {
            let band = |start: usize, n: usize| {
                dark(p, w, if right { w - start - n } else { start }, 0, n, h)
            };
            let mut size = 0;
            while size < w / 2 - min && band(size, step) {
                size += step;
            }
            if size < min {
                return 0;
            }
            size -= step;
            while size < w / 2 - min && band(size, 1) {
                size += 1;
            }
            size
        };
        let left = edge(false);
        if left != 0 {
            let right = edge(true);
            if right != 0 && known(w - left - right) {
                view.left = left;
                view.width = w - left - right;
            }
        }
        let width = view.width;
        if !known(width) && !(1.95..=2.62).contains(&(width as f64 / h as f64)) {
            return None;
        }
        if width < 1220 {
            let inner = (width as f64 * 9. / 16.).round_ties_even() as usize;
            let top = (h - inner) / 2;
            if dark(p, w, view.left, 0, width, top - 1)
                && dark(p, w, view.left, top + inner + 1, width, h - top - inner - 1)
            {
                view.top = top;
                view.height = inner;
            }
        }
        Some(view)
    }
    pub fn raw(self, (x, y): (i32, i32)) -> (i32, i32) {
        let project = |n: i32, size: usize, limit: i32| {
            ((n.clamp(0, limit - 1) as f64 * size as f64 / limit as f64).round_ties_even() as usize)
                .min(size - 1) as i32
        };
        (
            self.left as i32 + project(x, self.width, 1280),
            self.top as i32 + project(y, self.height, 720),
        )
    }
    pub fn scale(self) -> (f64, f64) {
        let d = self.width as f64 * 9. / (self.height as f64 * 16.);
        ((1. / d).min(1.), d.min(1.))
    }
    pub fn map(self, (x, y): (i32, i32)) -> (i32, i32) {
        let (sx, sy) = self.scale();
        (
            (640. + (x - 640) as f64 * sx).round_ties_even() as i32,
            (360. + (y - 360) as f64 * sy).round_ties_even() as i32,
        )
    }
    pub fn panel(self) -> Self {
        let (x, y) = self.map((0, 0));
        let (r, b) = self.map((1280, 720));
        Self {
            left: x as usize,
            top: y as usize,
            width: (r - x) as usize,
            height: (b - y) as usize,
        }
    }
    pub fn normalize(self, data: &[u8], stride: usize) -> Option<Vec<u8>> {
        let crop: Vec<_> = data
            .chunks_exact(3 * stride)
            .skip(self.top)
            .take(self.height)
            .flat_map(|row| {
                row[3 * self.left..3 * (self.left + self.width)]
                    .iter()
                    .copied()
            })
            .collect();
        if (self.width, self.height) == (1280, 720) {
            return Some(crop);
        }
        let img = ImageBuffer::<Rgb<u8>, _>::from_raw(self.width as u32, self.height as u32, crop)?;
        Some(resize(&img, 1280, 720, FilterType::Triangle).into_raw())
    }
}

#[test]
fn map_center_and_edge_coordinates_follow_distinct_anchors() {
    for (w, x, y) in [(1152, 0, 36), (1280, 0, 0), (1720, 164, 0)] {
        let view = View::parse(&vec![64; w * 720 * 3], w, 720).unwrap();
        assert_eq!(view.map((0, 0)), (x, y));
        assert_eq!(view.raw(view.map((640, 360))), (w as i32 / 2, 360));
    }
    let mut pixels = vec![0; 1720 * 720 * 3];
    for row in pixels.chunks_exact_mut(1720 * 3) {
        row[220 * 3..1500 * 3].fill(70);
    }
    let view = View::parse(&pixels, 1720, 720).unwrap();
    assert_eq!(view.raw((0, 0)), (220, 0));
    assert_eq!(view.panel(), View::STANDARD);
    let mut pixels = vec![0; 1152 * 720 * 3];
    pixels[36 * 1152 * 3..684 * 1152 * 3].fill(70);
    let view = View::parse(&pixels, 1152, 720).unwrap();
    assert_eq!(view.raw((0, 0)), (0, 36));
    assert_eq!(view.panel(), View::STANDARD);
}
