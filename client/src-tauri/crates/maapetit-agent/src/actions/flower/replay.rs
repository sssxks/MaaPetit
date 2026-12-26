//! Synthetic 1280×720 gameplay built from the shipped artwork. Only pointer
//! delivery, captures and time are simulated. All perception and planning run.
use super::{
    assets::{self, Icon},
    desktop::{Controls, Hold},
    progress::Request,
    Assets, Result, Screen, Workbench,
};
use image::{Rgb, RgbImage};
use petit_flower::Point;
use std::{cell::Cell, fs};

fn screen(assets: &Assets) -> RgbImage {
    let mut image = RgbImage::from_pixel(1280, 720, Rgb([60; 3]));
    let mut draw = |x: u32, y: u32, icon: &Icon| {
        let n = icon.pixels.len() / (icon.width * icon.height);
        for (i, p) in icon.pixels.chunks_exact(n).enumerate() {
            image[(x + (i % icon.width) as u32, y + (i / icon.width) as u32)] = if n == 3 {
                Rgb([p[0], p[1], p[2]])
            } else {
                Rgb([p[0]; 3])
            };
        }
    };
    draw(410, 472, &assets.plant);
    draw(1160, 75, &assets.selector);
    draw(1070, 75, &assets.ten);
    draw(0, 0, &assets.brush);
    draw(48, 0, &assets.moon);
    let yellow = Rgb([70, 210, 230]);
    for y in 498..507 {
        for x in 419..445 {
            image[(x, y)] = yellow;
        }
    }
    for y in 540..588 {
        for x in 34..82 {
            image[(x, y)] = yellow;
        }
    }
    for (i, v) in assets.flower.pixels.iter().enumerate() {
        if *v > 127 {
            image[((43 + i % 30) as u32, (547 + i / 30) as u32)] = Rgb([25; 3]);
        }
    }
    image::imageops::replace(&mut image, &assets::sample_card(), 600, 610);
    image
}

fn preview() -> RgbImage {
    let mut image = RgbImage::from_pixel(1280, 720, Rgb([60; 3]));
    for y in 150..571 {
        for x in 430..851 {
            let dx = (x as i32 - 615)
                .rem_euclid(50)
                .min((615 - x as i32).rem_euclid(50));
            let dy = (y as i32 - 335)
                .rem_euclid(50)
                .min((335 - y as i32).rem_euclid(50));
            if dx == 0 || dy == 0 || dx + dy <= 5 {
                image[(x, y)] = Rgb([190; 3]);
            }
        }
    }
    for y in 335..=385 {
        for x in 615..=665 {
            if x <= 617 || x >= 663 || y <= 337 || y >= 383 {
                image[(x, y)] = Rgb([50, 218, 109]);
            }
        }
    }
    image
}

struct Replay {
    bar: RgbImage,
    preview: RgbImage,
    position: Cell<Point>,
    holding: Cell<bool>,
    recalled: Cell<usize>,
    released: Cell<usize>,
    show_drop: Cell<bool>,
}

impl Replay {
    fn new(assets: &Assets) -> Self {
        Self {
            bar: screen(assets),
            preview: preview(),
            position: Cell::default(),
            holding: Cell::default(),
            recalled: Cell::default(),
            released: Cell::default(),
            show_drop: Cell::new(true),
        }
    }
}

impl Hold for &Replay {
    fn recall(&self) -> Result<()> {
        assert!(self.holding.replace(false));
        self.recalled.set(self.recalled.get() + 1);
        Ok(())
    }
    fn release(self: Box<Self>) -> Result<()> {
        if self.holding.replace(false) {
            assert_eq!(self.position.get(), (640, 360));
            assert_eq!(self.recalled.get(), 1);
            self.released.set(self.released.get() + 1);
        }
        Ok(())
    }
}
impl Controls for Replay {
    fn log(&self, text: &str) {
        eprintln!("{text}");
    }
    fn capture(&self) -> Result<Screen> {
        if self.holding.get() {
            return Ok(Screen(self.preview.clone()));
        }
        let mut frame = self.bar.clone();
        if self.show_drop.get() && self.released.get() > 0 {
            for y in 610..690 {
                for x in 600..680 {
                    frame[(x, y)] = Rgb([60; 3]);
                }
            }
            for y in 346..374 {
                for x in 626..654 {
                    frame[(x, y)] = Rgb([20, 80, 190]);
                }
            }
        }
        Ok(Screen(frame))
    }
    fn is_main(&self) -> bool {
        panic!("unexpected main HUD check")
    }
    fn key(&self, _: u8, _: u64) -> Result<()> {
        panic!("unexpected key")
    }
    fn wait(&self, _: u64) -> Result<()> {
        Ok(())
    }
    fn move_to(&self, p: Point, _: u64) -> Result<()> {
        self.position.set(p);
        Ok(())
    }
    fn click(&self, p: Point) -> Result<()> {
        assert!(matches!(p, (18, 19) | (66, 19)), "{p:?}");
        Ok(())
    }
    fn swipe(&self, from: Point, to: Point, _: u64, _: u64, right: bool) -> Result<()> {
        assert_eq!((from, to, right), ((640, 160), (640, 596), true));
        Ok(())
    }
    fn zoom_out(&self) -> Result<()> {
        Ok(())
    }
    fn dimensions(&self) -> Point {
        (1920, 1080)
    }
    fn cursor(&self) -> Result<Point> {
        Ok(self.position.get())
    }
    fn hold(&self, p: Point) -> Result<Box<dyn Hold + '_>> {
        assert!(p.0.abs_diff(640) <= 5 && p.1.abs_diff(650) <= 5);
        assert!(!self.holding.replace(true));
        Ok(Box::new(self))
    }
}

#[test]
fn scan_and_place_one_flower_from_the_workbench() {
    let dir = tempfile::tempdir().unwrap();
    let assets = assets::fixture();
    let io = Replay::new(&assets);
    let bench = Workbench {
        assets: &assets,
        io: &io,
    };
    bench.scan(dir.path(), "replay").unwrap();
    #[derive(serde::Deserialize)]
    struct Report {
        id: String,
        counts: std::collections::HashMap<String, u64>,
    }
    let report: Report =
        serde_json::from_slice(&fs::read(dir.path().join("flower_scan.json")).unwrap()).unwrap();
    assert_eq!(report.id, "replay");
    assert_eq!(report.counts.get(&assets.names[0]), Some(&1));
    let request = format!(
        r#"{{"mode":"place","track":true,"rows":1,"cols":1,"cells":["{}"],"obstacles":[false]}}"#,
        assets.names[0]
    );
    let Request::Place(params) = serde_json::from_str(&request).unwrap() else {
        panic!()
    };
    bench.place(dir.path(), &params).unwrap();
    assert_eq!((io.recalled.get(), io.released.get()), (1, 1));
    let io = Replay::new(&assets);
    io.show_drop.set(false);
    let bench = Workbench {
        assets: &assets,
        io: &io,
    };
    assert!(bench
        .place(dir.path(), &params)
        .unwrap_err()
        .contains("落位结果未知"));
    // A second invocation must stop at the pending marker before touching the game.
    assert!(bench
        .place(dir.path(), &params)
        .unwrap_err()
        .contains("落位结果未知"));
    assert_eq!((io.recalled.get(), io.released.get()), (1, 1));
}
