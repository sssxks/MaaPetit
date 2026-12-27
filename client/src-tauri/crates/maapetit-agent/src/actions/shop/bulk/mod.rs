mod desktop;
mod flow;
mod icons;
mod network;
mod pixels;
mod policy;
mod preview;
mod reward;
mod runtime;

use crate::actions::{cv, viewport};

pub(in crate::actions) use desktop::run;

type Point = (i32, i32);
type Roi = [i32; 4];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Item {
    Meat,
    Egg,
    Milk,
}
const ITEMS: [Item; 3] = [Item::Meat, Item::Egg, Item::Milk];
impl Item {
    fn key(self) -> &'static str {
        match self {
            Self::Meat => "meat",
            Self::Egg => "egg",
            Self::Milk => "milk",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Meat => "肉",
            Self::Egg => "蛋",
            Self::Milk => "奶",
        }
    }
}

fn round(x: f64) -> i32 {
    x.round_ties_even() as i32
}

#[derive(Clone, Copy, Debug)]
struct Card {
    center: Point,
    score: f64,
    dim: bool,
}

#[derive(Clone, Copy, Debug)]
struct Modal(Roi);
impl Modal {
    fn at(self, x: f64, y: f64) -> Point {
        let [a, b, w, h] = self.0;
        (
            round(a as f64 + x * w as f64),
            round(b as f64 + y * h as f64),
        )
    }
    fn cancel(self) -> Point {
        self.at(0.313, 0.902)
    }
    fn buy(self) -> Point {
        self.at(0.696, 0.902)
    }
    fn preview(self) -> Roi {
        let (x, y) = self.at(0.04, 0.18);
        [
            x,
            y,
            round(0.32 * self.0[2] as f64),
            round(0.56 * self.0[3] as f64),
        ]
    }
}

#[test]
#[ignore = "requires MAAFW_BINARY_PATH containing the packaged runtime"]
fn bundled_correlations_and_resize() {
    let cv = cv::Cv::load().expect("bundled OpenCV C API");
    let data: Vec<u8> = (0..75).map(|x| (x * x % 251) as u8).collect();
    let tpl: Vec<_> = data[18..27].iter().chain(&data[33..42]).copied().collect();
    let (score, x, y) = cv.best(&data, 5, &tpl, 3, 3);
    assert_eq!((x, y), (1, 1));
    assert!(score > 0.999);
    assert_eq!(cv.resize(&data, 5, 3, (5, 5), cv::AREA), data);
    assert_eq!(cv.ccorr(&[2.; 12], 2, &[3.; 3], 1, 3), vec![18.; 4]);
}
#[cfg(test)]
mod replay;
