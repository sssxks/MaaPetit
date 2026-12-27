//! Conservative prefilter for the small opaque HUD prompts. The shared
//! matcher still chooses the center by color and centered correlation.
use super::super::color_template::{Pixels, Template};
use image::RgbaImage;

pub(super) struct Glyph {
    template: Template,
    samples: Vec<(usize, i32)>,
    width: usize,
    height: usize,
    power: f64,
}

impl Glyph {
    pub fn new(image: &RgbaImage) -> Option<Self> {
        let template = Template::from_image(image)?;
        let mut samples = Vec::new();
        let mut power = 0.;
        for (x, y, p) in image.enumerate_pixels() {
            let [r, g, b, a] = p.0.map(i32::from);
            if a == 0 {
                continue;
            }
            power += f64::from(r * r + g * g + b * b);
            samples.push((y as usize * 1280 + x as usize, r + g + b));
        }
        // Test the brightest strokes first. Background pixels have little
        // discriminating power and can safely be omitted from a lower bound.
        samples.sort_unstable_by_key(|&(_, v)| std::cmp::Reverse(v));
        samples.truncate(samples.len().div_ceil(5));
        Some(Self {
            template,
            samples,
            width: image.width() as usize,
            height: image.height() as usize,
            power,
        })
    }

    pub fn center(
        &self,
        p: &Pixels,
        [x, y, w, h]: [usize; 4],
        sq: f64,
        cc: f64,
    ) -> Option<(i32, i32)> {
        // D = ||I-T||² <= d ||I|| ||T|| implies ||I||/||T|| <= r
        // by the reverse triangle inequality. Each pixel's squared channel
        // sum difference is at most three times its RGB squared distance.
        let d = 1. - sq;
        let r = (d + (d * d + 4.).sqrt()) / 2.;
        let limit = (3. * d * r * self.power).ceil() as i64;
        let mut bounds = None;
        for top in y..=y + h.checked_sub(self.height)? {
            'candidate: for left in x..=x + w.checked_sub(self.width)? {
                let start = top * 1280 + left;
                let mut sum = 0i64;
                for &(offset, v) in &self.samples {
                    let [b, g, r] = p[start + offset].map(i32::from);
                    sum += i64::from((b + g + r - v).pow(2));
                    if sum > limit {
                        continue 'candidate;
                    }
                }
                let (l, _, right, bottom) = bounds.get_or_insert((left, top, left, top));
                *l = (*l).min(left);
                *right = (*right).max(left);
                *bottom = top;
            }
        }
        let (l, t, right, bottom) = bounds?;
        self.template.center(
            p,
            [l, t, right - l + self.width, bottom - t + self.height],
            sq,
            cc,
        )
    }
}
