//! Touch layout of Glenn's Goods, in the same 1280×576 frame as the coast.
mod grid;
mod picker;
mod text;

use crate::TextLine;
pub use grid::{FoodGrid, FoodSlot};
use petit_flower::{Bounds, components};
pub use picker::Serving;
pub use text::{LineReader, RecipeNames, dish_stamina, unit_price};

const WIDTH: usize = 1280;
const HEIGHT: usize = 576;
type Rect = [usize; 4];

#[derive(Clone, Copy)]
pub struct FoodView<'a>(&'a [u32]);

fn rgb(p: u32) -> [u8; 3] {
    let [b, g, r, _] = p.to_le_bytes();
    [r, g, b]
}

impl<'a> FoodView<'a> {
    pub fn new(data: &'a [u32]) -> Option<Self> {
        (data.len() == WIDTH * HEIGHT).then_some(Self(data))
    }

    fn pixels(self, [x, y, right, bottom]: Rect) -> impl Iterator<Item = [u8; 3]> + 'a {
        self.0[y * WIDTH..bottom * WIDTH]
            .as_chunks::<WIDTH>()
            .0
            .iter()
            .flat_map(move |row| row[x..right].iter().copied().map(rgb))
    }

    fn count(self, rect: Rect, f: impl Fn([u8; 3]) -> bool) -> usize {
        self.pixels(rect).filter(|&p| f(p)).count()
    }

    fn blobs(self, rect: Rect, f: impl Fn([u8; 3]) -> bool) -> Vec<Bounds> {
        let mut mask: Vec<_> = self.pixels(rect).map(f).collect();
        let mut boxes = components(&mut mask, rect[2] - rect[0]);
        for b in &mut boxes {
            b.x += rect[0];
            b.y += rect[1];
        }
        boxes
    }

    pub fn line(self, rect: Rect) -> Option<TextLine<'a>> {
        TextLine::crop(self.0, WIDTH, rect)
    }

    /// Fast structural check after the initial title and buy-label OCR.
    pub fn shop(self) -> bool {
        self.count([62, 510, 186, 543], |[r, g, b]| {
            (43..=69).contains(&r) && g < 63 && b < 62
        }) > 2400
            && self.count([1101, 18, 1194, 41], |[_, g, _]| g < 116) > 820
            && self.count([1195, 59, 1241, 109], |[_, g, _]| g > 164) > 1700
            && self.count([1199, 522, 1252, 555], |[_, g, _]| g > 155) > 780
    }

    pub fn consumables(self) -> bool {
        self.count([1204, 128, 1250, 177], |[_, g, _]| g < 100) > 720
    }

    pub fn filter(self) -> bool {
        self.count([986, 259, 1089, 495], |[_, g, _]| g < 99) > 13000
    }

    /// The disabled sell button is translucent and has a two-line label.
    /// The active button has an opaque left cap and bright text.
    pub fn empty(self) -> bool {
        self.count([701, 509, 747, 543], |[_, g, _]| g < 62) < 200
            && self.count([707, 512, 842, 542], |[_, g, _]| g > 223) < 80
    }

    pub fn details(self) -> bool {
        self.count([660, 320, 888, 361], |[r, g, b]| {
            r > 204 && (130..203).contains(&g) && b < 81
        }) > 750
            && self.count([634, 209, 644, 294], |[r, g, b]| {
                r > 210 && g > 209 && b > 178
            }) > 788
    }

    pub fn wraps(self) -> bool {
        self.count([654, 149, 900, 158], |[_, g, _]| g < 165) > 55
    }

    pub fn picker(self) -> bool {
        let pale = |[_, g, _]: [u8; 3]| g > 200;
        let dark = |[_, g, _]: [u8; 3]| g < 96;
        self.count([308, 160, 324, 376], pale) > 3200
            && self.count([954, 162, 969, 369], pale) > 2840
            && self.count([474, 444, 519, 471], dark) > 860
            && self.count([701, 444, 756, 471], dark) > 820
            && self.count([428, 93, 519, 122], dark) > 2210
    }
}
