//! Offline BGR replay. Keep the full vision and purchase paths in the loop.
use super::{
    flow::{Completion, Outcome, Shop},
    icons::Icons,
    network::Guard,
    pixels::{Dialog, Pixels},
    policy::{Hit, Order},
    reward::Rewards,
    runtime::{Host, Result, Screen, Stop},
    Point, Roi,
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
    time::Duration,
};

fn paint(data: &mut [u8], [x, y, w, h]: Roi, color: [u8; 3]) {
    for row in y..y + h {
        let start = ((row * 1280 + x) * 3) as usize;
        for p in data[start..start + w as usize * 3]
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
        {
            p.copy_from_slice(&color)
        }
    }
}
fn paste(data: &mut [u8], key: &str, x: usize, y: usize) {
    let path =
        crate::test_support::resources().join(format!("image/exploration/shop_{key}_icon.png"));
    let icon = image::open(path).unwrap().into_rgba8();
    for (i, j, p) in icon.enumerate_pixels() {
        let pos = ((y + j as usize - 37) * 1280 + x + i as usize - 37) * 3;
        let a = p[3] as u32;
        for c in 0..3 {
            data[pos + c] = ((p[2 - c] as u32 * a + data[pos + c] as u32 * (255 - a)) / 255) as u8;
        }
    }
}
fn grid() -> Vec<u8> {
    let mut data = vec![112; 1280 * 720 * 3];
    paint(&mut data, [444, 88, 123, 9], [210, 244, 250]);
    paint(&mut data, [552, 152, 151, 138], [183, 202, 203]);
    paint(&mut data, [552, 290, 151, 47], [64, 67, 68]);
    paste(&mut data, "meat", 627, 209);
    data
}
fn panel(key: &str, full: bool) -> Vec<u8> {
    let mut data = vec![125; 1280 * 720 * 3];
    paint(&mut data, [290, 110, 701, 40], [66, 65, 60]);
    paint(&mut data, [290, 150, 701, 416], [218, 235, 238]);
    paint(&mut data, [365, 274, 130, 130], [175, 160, 122]);
    paste(&mut data, key, 430, 337);
    paint(&mut data, [830, 433, 28, 28], [85, 195, 235]);
    paint(
        &mut data,
        [681, 368, 193, 23],
        if full { [95, 208, 240] } else { [55; 3] },
    );
    paint(
        &mut data,
        [890, 363, 32, 32],
        if full { [140; 3] } else { [55; 3] },
    );
    paint(&mut data, [398, 498, 221, 53], [50; 3]);
    paint(&mut data, [667, 498, 221, 53], [50; 3]);
    data
}
#[test]
fn currency_and_gap_are_independent_of_quantity() {
    let mut data = panel("meat", true);
    let m = Pixels::new(&data).modal().unwrap();
    assert!(Pixels::new(&data).full(m));
    paint(&mut data, [890, 363, 32, 32], [255; 3]);
    assert!(!Pixels::new(&data).full(m));
    paint(&mut data, [830, 433, 28, 28], [215, 150, 110]);
    assert!(Pixels::new(&data).modal().is_none());
    assert_eq!(
        Pixels::new(&data).unexpected(),
        Some(Dialog::Pair(m.cancel()))
    );
    paint(&mut data, [600, 498, 90, 53], [50; 3]);
    paint(&mut data, [632, 519, 16, 10], [218, 235, 238]);
    assert_eq!(Pixels::new(&data).unexpected(), Some(Dialog::Single));
}

#[derive(Clone)]
struct Scene {
    image: Arc<Vec<u8>>,
    stock: Option<u32>,
}
impl Scene {
    fn new(image: Vec<u8>, stock: Option<u32>) -> Self {
        Self {
            image: Arc::new(image),
            stock,
        }
    }
}
impl Screen for Scene {
    fn pixels(&self) -> Pixels<'_> {
        Pixels::new(&self.image)
    }
    fn read(&self, roi: Roi) -> Result<Vec<Hit>> {
        match (roi, self.stock) {
            ([80, 0, 1120, 145], _) => Ok(vec![Hit::new("杂货小物", [450, 50, 110, 32], 1.)]),
            ([290, 100, 701, 466], Some(n)) => Ok(vec![
                Hit::new("购买物品", [585, 120, 110, 26], 1.),
                Hit::new("肉", [558, 175, 90, 28], 1.),
                Hit::new(&n.to_string(), [623, 223, 24, 14], 1.),
                Hit::new("购买", [742, 510, 70, 26], 1.),
            ]),
            ([260, 80, 760, 620] | [180, 70, 920, 580], _) => Ok(vec![]),
            ([290, 100, 701, 466], None) => Err(Stop::Ocr),
            _ => panic!("unexpected OCR {roi:?}"),
        }
    }
}
#[derive(Default)]
struct Replay {
    scenes: Vec<Scene>,
    index: Cell<usize>,
    elapsed: Cell<u64>,
    clicks: RefCell<Vec<(Point, u64)>>,
    drags: Cell<u32>,
    stop: Option<usize>,
}
impl Host for Replay {
    type Frame = Scene;
    fn capture(&self) -> Result<Scene> {
        self.check()?;
        let i = self.index.get();
        self.index.set(i + 1);
        self.scenes.get(i).cloned().ok_or(Stop::Capture)
    }
    fn check(&self) -> Result {
        if Some(self.index.get()) == self.stop {
            Err(Stop::Manual)
        } else {
            Ok(())
        }
    }
    fn now(&self) -> Duration {
        Duration::from_millis(self.elapsed.get())
    }
    fn log(&self, _: &str) {}
    fn sleep(&self, ms: u64) -> Result {
        self.check()?;
        self.elapsed.set(self.elapsed.get() + ms);
        Ok(())
    }
    fn press(&self, p: Point, delay: u64, alt: bool) -> Result {
        self.check()?;
        assert!(!alt);
        self.clicks.borrow_mut().push((p, delay));
        self.sleep(delay)
    }
    fn drag(&self, p: Point, q: Point) -> Result {
        self.check()?;
        assert_eq!((p, q), ((681, 380), (873, 380)));
        self.drags.set(self.drags.get() + 1);
        self.sleep(430)
    }
    fn scroll(&self, _: i32) -> Result {
        panic!("unexpected scroll")
    }
}
impl Replay {
    fn start() -> Self {
        let g = Scene::new(grid(), None);
        Self {
            scenes: vec![
                g.clone(),
                g,
                Scene::new(panel("meat", false), Some(19)),
                Scene::new(panel("meat", true), Some(19)),
            ],
            ..Self::default()
        }
    }
    fn run(&self) -> Outcome {
        let root = crate::test_support::resources().join("image");
        let mut shop = Shop {
            host: self,
            icons: Icons::load(&root).unwrap(),
            rewards: Rewards::load(&root),
            network: Guard::new(&Value::Null, &Value::Null),
        };
        shop.run(&Order::parse(&json!({"items":["meat"],"loops":1})))
    }
}

#[test]
#[ignore = "requires MAAFW_BINARY_PATH containing the packaged runtime"]
fn inspection_never_resubmits_and_requires_two_identical_increases() {
    let mut replay = Replay::start();
    let grid = replay.scenes[0].clone();
    replay.scenes.extend(std::iter::repeat_n(grid.clone(), 16));
    for n in [29, 20, 29, 29] {
        replay.scenes.push(Scene {
            image: replay.scenes[2].image.clone(),
            stock: Some(n),
        })
    }
    replay.scenes.extend([grid.clone(), grid.clone(), grid]);
    let out = replay.run();
    assert_eq!(out.result, Ok(Completion::Purchased));
    assert_eq!(out.counts, [1, 0, 0]);
    assert_eq!(replay.index.get(), replay.scenes.len());
    assert_eq!(replay.drags.get(), 1);
    assert_eq!(
        *replay.clicks.borrow(),
        [
            ((627, 218), 300),
            ((778, 525), 250),
            ((627, 218), 320),
            ((509, 525), 180)
        ]
    );
}

#[test]
#[ignore = "requires MAAFW_BINARY_PATH containing the packaged runtime"]
fn stop_or_preview_change_after_drag_cannot_submit() {
    for stop in [None, Some(4)] {
        let mut replay = Replay::start();
        replay.stop = stop;
        if stop.is_none() {
            replay.scenes[3] = Scene::new(panel("egg", true), Some(19))
        }
        let out = replay.run();
        assert_eq!(out.counts, [0; 3]);
        if stop.is_some() {
            assert_eq!(out.result, Err(Stop::Manual));
            assert_eq!(*replay.clicks.borrow(), [((627, 218), 300)]);
        } else {
            assert_eq!(out.result, Err(Stop::Verify));
            assert_eq!(
                *replay.clicks.borrow(),
                [((627, 218), 300), ((509, 525), 400)]
            );
        }
    }
}

#[test]
#[ignore = "requires MAAFW_BINARY_PATH containing the packaged runtime"]
fn missing_frames_and_recognition_failures_never_trigger_a_retry() {
    let mut unreadable = Replay::start();
    unreadable.scenes[2].stock = None;
    assert_eq!(unreadable.run().result, Err(Stop::Ocr));
    assert_eq!(unreadable.drags.get(), 0);
    assert_eq!(*unreadable.clicks.borrow(), [((627, 218), 300)]);

    let no_reward = Replay::start();
    let outcome = no_reward.run();
    assert_eq!(outcome.result, Err(Stop::Capture));
    assert_eq!(outcome.counts, [0; 3]);
    assert_eq!(
        *no_reward.clicks.borrow(),
        [((627, 218), 300), ((778, 525), 250)]
    );
}

#[test]
#[ignore = "requires MAAFW_BINARY_PATH containing the packaged runtime"]
fn a_confirmed_deal_survives_return_failure_and_only_five_dismissals() {
    let mut replay = Replay::start();
    let mut image = vec![26; 1280 * 720 * 3];
    paint(&mut image, [560, 103, 140, 27], [80, 205, 246]);
    paint(&mut image, [580, 645, 110, 21], [220; 3]);
    replay
        .scenes
        .extend(std::iter::repeat_n(Scene::new(image, None), 7));
    let outcome = replay.run();
    assert_eq!(outcome.result, Err(Stop::Return));
    assert_eq!(outcome.counts, [1, 0, 0]);
    assert_eq!(
        &replay.clicks.borrow()[2..],
        &[
            ((640, 675), 160),
            ((640, 675), 320),
            ((640, 675), 320),
            ((640, 675), 320),
            ((640, 675), 320)
        ]
    );
}
