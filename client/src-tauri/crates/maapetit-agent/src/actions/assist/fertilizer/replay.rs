use super::*;

fn paint(pixels: &mut [[u8; 3]], [x, y, w, h]: Rect, v: u8) {
    for row in &mut pixels.as_chunks_mut::<1280>().0[y as usize..(y + h) as usize] {
        row[x as usize..(x + w) as usize].fill([v; 3]);
    }
}

struct Replay {
    base: Instant,
    page: Page,
    panel: Vec<[u8; 3]>,
    scene: Vec<[u8; 3]>,
}

impl Replay {
    fn new() -> Self {
        let mut scene = vec![[0; 3]; 1280 * 720];
        scene[400 * 1280..].fill([0, 180, 0]);
        let mut panel = scene.clone();
        paint(&mut panel, [68, 140, 26, 430], 230);
        paint(&mut panel, [1200, 22, 40, 18], 230);
        paint(&mut panel, [1042, 652, 87, 28], 50);
        paint(&mut panel, [1042, 652, 40, 28], 230);
        let view = Panel::new(&panel);
        assert!(view.visible());
        let page = Page {
            close_icon: view.close_icon(),
            ..Page::default()
        };
        Self {
            base: Instant::now(),
            page,
            panel,
            scene,
        }
    }
    fn at(&self, ms: u64) -> Instant {
        self.base + Duration::from_millis(ms)
    }
    fn click(&self, time: u64) -> Click {
        Click {
            pressed: self.at(time - 50),
            released: self.at(time),
            started_ms: time as i64,
        }
    }
    fn ready(&mut self, at: u64) {
        let view = Panel::new(&self.panel);
        self.page
            .observe(&view, self.at(at), self.at(at), Samples::default(), |r| {
                if r[0] == 1160 {
                    "17/50".into()
                } else {
                    "50份开始配肥".into()
                }
            });
    }
    fn scene(&mut self, at: u64, clicks: Vec<Click>) -> Observation {
        self.page.observe(
            &Panel::new(&self.scene),
            self.at(at),
            self.at(at),
            Samples { held: None, clicks },
            |_| panic!("OCR on world frame"),
        )
    }
    fn finish(&mut self, at: u64) -> Option<Start> {
        let first = self.scene(at, vec![]);
        match first {
            Observation::Closed(None) => None,
            Observation::Closed(Some(_)) => panic!("first world frame must not trigger"),
            Observation::Watching => match self.scene(at + 100, vec![]) {
                Observation::Closed(event) => event,
                Observation::Watching => panic!("two confirmed world frames"),
            },
        }
    }
}

#[test]
fn replay_click_timing_and_changed_recipes() {
    for (scenario, expected) in [
        ("retry", Some((2800, 50, 800))),
        ("new_recipe", Some((1750, 10, 160))),
        ("no_new_click", None),
        ("double", Some((1000, 50, 800))),
        ("late_confirmation", Some((1000, 50, 800))),
        ("expired", None),
        ("overlay", None),
        ("empty", None),
        ("ocr_miss", Some((1000, 50, 800))),
        ("stale", None),
        ("conflict", None),
        ("zero", None),
    ] {
        let mut r = Replay::new();
        r.ready(if scenario == "stale" { 100 } else { 700 });
        let mut clicks = vec![r.click(1000)];
        let mut close = 1200;
        let mut capture = 930;
        let mut now = 1010;
        match scenario {
            "double" => {
                clicks.push(r.click(1090));
                now = 1100;
            }
            "late_confirmation" => close = 2960,
            "expired" => close = 3100,
            "overlay" => {
                let dim: Vec<_> = r
                    .panel
                    .iter()
                    .map(|p| p.map(|v| (v as f32 * 0.72) as u8))
                    .collect();
                for t in [1100, 1200] {
                    let result = r.page.observe(
                        &Panel::new(&dim),
                        r.at(t),
                        r.at(t),
                        Samples {
                            held: None,
                            clicks: std::mem::take(&mut clicks),
                        },
                        |_| panic!(),
                    );
                    assert!(matches!(result, Observation::Watching));
                }
                capture = 1300;
                now = 1310;
                close = 3200;
            }
            "retry" | "new_recipe" | "no_new_click" => {
                r.page.observe(
                    &Panel::new(&r.panel),
                    r.at(1290),
                    r.at(1300),
                    Samples { held: None, clicks },
                    |_| panic!("unchanged signature"),
                );
                if scenario == "retry" {
                    clicks = vec![r.click(2800)];
                    capture = 2840;
                    now = 2850;
                    close = 2950;
                } else {
                    paint(&mut r.panel, [1016, 581, 112, 45], 230);
                    clicks = if scenario == "new_recipe" {
                        vec![r.click(1750)]
                    } else {
                        vec![]
                    };
                    capture = 1680;
                    now = 1760;
                    close = 1900;
                }
            }
            _ => {
                paint(&mut r.panel, [1016, 581, 112, 45], 230);
                if scenario == "empty" {
                    paint(&mut r.panel, [1042, 652, 87, 28], 150);
                }
            }
        }
        r.page.observe(
            &Panel::new(&r.panel),
            r.at(capture),
            r.at(now),
            Samples { held: None, clicks },
            |roi| {
                if roi[0] == 1160 {
                    return if scenario == "zero" {
                        "0/50".into()
                    } else {
                        "3/50".into()
                    };
                }
                match scenario {
                    "new_recipe" | "no_new_click" => "10份开始配肥".into(),
                    "conflict" => "8小时50份开始配肥".into(),
                    _ => String::new(),
                }
            },
        );
        let got = r
            .finish(close)
            .map(|e| (e.started_ms, e.batch.bags, e.batch.minutes));
        assert_eq!(got, expected, "{scenario}");
    }
}

#[test]
fn held_button_and_partial_exit_never_start_the_timer() {
    let mut r = Replay::new();
    r.ready(700);
    paint(&mut r.panel, [1042, 652, 87, 28], 150);
    let held = Samples {
        held: Some(r.at(950)),
        clicks: vec![],
    };
    r.page
        .observe(&Panel::new(&r.panel), r.at(980), r.at(990), held, |_| {
            panic!("held button")
        });
    assert_eq!(r.page.batch.unwrap().bags, 50);
    paint(&mut r.scene, [68, 140, 26, 430], 230);
    assert!(matches!(
        r.scene(1100, vec![r.click(1000)]),
        Observation::Watching
    ));
    assert!(matches!(r.scene(1200, vec![]), Observation::Watching));
    r.scene.fill([0; 3]);
    assert!(matches!(r.scene(1300, vec![]), Observation::Watching));
    assert!(matches!(r.scene(1400, vec![]), Observation::Watching));
    r.scene[400 * 1280..].fill([0, 180, 0]);
    let event = r.finish(1500).unwrap();
    let mut data = Vec::new();
    event.send(&mut data).unwrap();
    let line = std::str::from_utf8(&data)
        .unwrap()
        .strip_prefix(PREFIX)
        .unwrap();
    assert!(line.len() <= 256);
    let value: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(value["kind"], "fertilizer.started");
    assert_eq!(value["startedAt"], 1000);
    assert_eq!(value["bags"], 50);
    assert_eq!(value["minutes"], 800);
    assert_eq!(value["id"].as_str().unwrap().len(), 32);
}
