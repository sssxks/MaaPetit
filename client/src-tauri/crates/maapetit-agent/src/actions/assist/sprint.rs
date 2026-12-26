use super::jump::color;
use image::{GrayImage, Luma};
use imageproc::region_labelling::{connected_components, Connectivity};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};

pub(super) fn moving() -> bool {
    // SAFETY: read virtual-key state without modifying the input queue.
    let down = |key| unsafe { GetAsyncKeyState(key) } < 0;
    ![VK_MENU, VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN]
        .iter()
        .any(|vk| down(vk.0.into()))
        && b"WASD".iter().any(|key| down((*key).into()))
}

#[derive(Default)]
struct Region {
    count: u32,
    x_sum: u32,
    y_sum: u32,
    min_x: u32,
    max_x: u32,
    min_y: u32,
    max_y: u32,
}

impl Region {
    fn add(&mut self, x: u32, y: u32) {
        if self.count == 0 {
            self.min_x = x;
            self.min_y = y;
        }
        self.count += 1;
        self.x_sum += x;
        self.y_sum += y;
        self.min_x = self.min_x.min(x);
        self.max_x = self.max_x.max(x);
        self.min_y = self.min_y.min(y);
        self.max_y = self.max_y.max(y);
    }

    fn runner(&self) -> bool {
        let (w, h) = (self.max_x - self.min_x + 1, self.max_y - self.min_y + 1);
        (23..=39).contains(&w)
            && (27..=46).contains(&h)
            && (28 * w * h..=65 * w * h).contains(&(100 * self.count))
            && self.x_sum.abs_diff(22 * self.count) <= 9 * self.count
            && self.y_sum.abs_diff(29 * self.count) <= 7 * self.count
    }
}

fn has_runner(frame: &[u8]) -> bool {
    let cream = GrayImage::from_fn(46, 55, |x, y| {
        let [h, s, v] = color(frame, 1201 + x as usize, 640 + y as usize);
        Luma([u8::from(
            v >= 185 && s <= 75 && (s <= 26 || (14..=42).contains(&h)),
        )])
    });
    let labels = connected_components(&cream, Connectivity::Eight, Luma([0]));
    let mut components = Vec::<Region>::new();
    for (x, y, p) in labels.enumerate_pixels() {
        let label = p[0] as usize;
        if label == 0 {
            continue;
        }
        if label > components.len() {
            components.resize_with(label, Region::default);
        }
        components[label - 1].add(x, y);
    }
    components.iter().any(Region::runner)
}

#[derive(Default)]
struct Gold {
    pixels: u32,
    bright: u32,
    samples: Vec<[u8; 2]>,
}
impl Gold {
    fn fraction(&self) -> f64 {
        self.samples.len() as f64 / self.pixels as f64
    }
    fn bright(&self) -> f64 {
        f64::from(self.bright) / f64::from(self.pixels)
    }
    fn median(&mut self, channel: usize) -> f64 {
        self.samples.sort_unstable_by_key(|p| p[channel]);
        let n = self.samples.len();
        (f64::from(self.samples[(n - 1) / 2][channel]) + f64::from(self.samples[n / 2][channel]))
            * 0.5
    }
}

fn glow(frame: &[u8]) -> bool {
    let (mut inner, mut outer) = (Gold::default(), Gold::default());
    let (mut sums, mut squares) = ([0.; 2], [0.; 2]);
    for y in 643..707 {
        for x in 1193..1260 {
            let [h, s, v] = color(frame, x, y);
            let stats = if (1205..1248).contains(&x) && (655..695).contains(&y) {
                for (k, value) in [s, v].into_iter().enumerate() {
                    let z = f64::from(value);
                    sums[k] += z;
                    squares[k] += z * z;
                }
                &mut inner
            } else {
                &mut outer
            };
            stats.pixels += 1;
            if (15..=36).contains(&h) && s >= 75 && v >= 155 {
                stats.samples.push([s, v]);
                stats.bright += u32::from(s >= 135 && v >= 200);
            }
        }
    }
    let n = f64::from(inner.pixels);
    let variance = |i: usize| squares[i] / n - (sums[i] / n).powi(2);
    if !(0.08..0.92).contains(&inner.fraction()) || (variance(0) < 324. && variance(1) < 144.) {
        return false;
    }
    if inner.bright() - outer.bright() >= 0.08 {
        return true;
    }
    if inner.fraction() - outer.fraction() < 0.08 {
        return false;
    }
    outer.fraction() < 0.2
        || inner.median(0) - outer.median(0) >= 18.
        || inner.median(1) - outer.median(1) >= 16.
}

pub(super) fn walking(frame: &[u8]) -> bool {
    has_runner(frame) && !glow(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;
    use imageproc::{
        drawing::{draw_filled_circle_mut, draw_polygon_mut},
        point::Point,
    };
    #[test]
    fn requires_the_runner_and_excludes_a_lit_button() {
        for running in [false, true] {
            let mut frame = image::RgbImage::from_pixel(1280, 720, Rgb([48, 52, 58]));
            if running {
                draw_filled_circle_mut(&mut frame, (1224, 670), 21, Rgb([32, 170, 235]));
            }
            assert!(!walking(frame.as_raw()));
            let runner = [
                (1218, 651),
                (1221, 655),
                (1228, 655),
                (1234, 660),
                (1236, 665),
                (1231, 671),
                (1225, 672),
                (1233, 677),
                (1238, 675),
                (1240, 680),
                (1233, 688),
                (1228, 684),
                (1222, 677),
                (1218, 674),
                (1212, 682),
                (1207, 680),
                (1209, 674),
                (1215, 668),
                (1219, 667),
                (1217, 661),
            ]
            .map(|(x, y)| Point::new(x, y));
            draw_polygon_mut(&mut frame, &runner, Rgb([220, 241, 253]));
            assert_eq!(walking(frame.as_raw()), !running);
        }
    }
}
