use image::{GrayImage, Luma};
use imageproc::region_labelling::{connected_components, Connectivity};

#[derive(Default)]
pub(in crate::actions) struct Region {
    pub(in crate::actions) count: u32,
    pub(in crate::actions) x_sum: u32,
    pub(in crate::actions) y_sum: u32,
    pub(in crate::actions) min_x: u32,
    pub(in crate::actions) max_x: u32,
    pub(in crate::actions) min_y: u32,
    pub(in crate::actions) max_y: u32,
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
}

pub(in crate::actions) fn regions(mask: &GrayImage) -> Vec<Region> {
    let labels = connected_components(mask, Connectivity::Eight, Luma([0]));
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
    components
}
