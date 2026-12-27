#![cfg(test)]
use super::{
    super::{
        claim::{self, Point, Roi, Screen},
        cv::Cv,
        start_game::Step,
        vision::TextHit,
    },
    desktop::{Host, Key, Result, Stop},
    motion::Walk,
    options::Options,
    reward::Reward,
    runtime::Run,
    Detection,
};
use serde_json::{json, Value};
use std::{env, fs, path::PathBuf, rc::Rc};
struct Frame(Vec<u8>, &'static str);
impl Screen for Frame {
    fn read(&self, roi: Roi) -> claim::Result<Vec<TextHit>> {
        if !self.1.is_empty()
            && roi
                == if self.1 == "获得了青蟹" {
                    [64, 326, 450, 128]
                } else {
                    [260, 110, 760, 250]
                }
        {
            return Ok(vec![TextHit {
                text: self.1.into(),
                score: 1.,
                rect: maa_framework::common::Rect {
                    x: 69,
                    y: 400,
                    width: 155,
                    height: 24,
                },
            }]);
        }
        Ok(vec![])
    }
    fn masked_read(&self, _: [usize; 4], _: Roi) -> claim::Result<Vec<TextHit>> {
        Ok(vec![])
    }
    fn locate(&self, name: &str, _: Roi, _: f64) -> Option<Point> {
        (name == "fishing/tool_tab.png"
            && self.0[(578 * 1280 + 1190) * 3..][..120]
                .chunks_exact(3)
                .any(|p| p != [110, 90, 75]))
        .then_some((1210, 592))
    }
    fn pixels(&self) -> &[u8] {
        &self.0
    }
}
struct Replay {
    coast: bool,
    chase: Option<(Detection, bool)>,
    frame: Rc<Frame>,
    after: Option<Rc<Frame>>,
    clock: f64,
    events: Vec<Value>,
    journal: Vec<&'static str>,
    held: std::collections::BTreeSet<&'static str>,
    cancel: usize,
    remaining: usize,
}
impl Host for Replay {
    type Image = Frame;
    fn detections(&self, f: &Frame) -> Option<Vec<Detection>> {
        if let Some((t, visible)) = self.chase {
            return Some(visible.then_some(t).into_iter().collect());
        }
        self.after.as_ref().map(|_| {
            if !f.1.is_empty() {
                vec![]
            } else {
                vec![Detection {
                    id: 0,
                    rect: if self.coast {
                        [615., 340., 665., 380.]
                    } else {
                        [615., 400., 665., 440.]
                    },
                    score: 0.93,
                    warning: None,
                }]
            }
        })
    }
    fn check(&self) -> Result {
        if self.events.len() >= self.cancel {
            Err(Stop::Stopped)
        } else {
            Ok(())
        }
    }
    fn scale(&self) -> f64 {
        1.
    }
    fn now(&self) -> f64 {
        self.clock
    }
    fn wait(&mut self, t: f64) -> Result {
        self.events
            .push(json!(["wait", (t * 1e6).round_ties_even() as i64]));
        self.clock += t;
        self.check()
    }
    fn capture(&mut self, _: &Cv) -> Result<Rc<Frame>> {
        self.events.push(json!(["capture"]));
        self.remaining = self.remaining.checked_sub(1).ok_or(Stop::Stopped)?;
        if self.chase.is_some() {
            return Ok(Rc::new(Frame(self.frame.0.clone(), "")));
        }
        Ok(self.frame.clone())
    }
    fn turn(&mut self, x: i32, y: i32) -> Result {
        self.events.push(json!(["turn", x, y]));
        Ok(())
    }
    fn point(&mut self, (x, y): Point, click: bool) -> Result {
        self.events
            .push(json!([if click { "click" } else { "move" }, x, y]));
        Ok(())
    }
    fn set(&mut self, k: Key, down: bool) -> Result {
        if down {
            assert!(self.held.insert(k.name()));
        } else {
            assert!(self.held.remove(k.name()));
        }
        self.events
            .push(json!([if down { "down" } else { "up" }, k.name()]));
        Ok(())
    }
    fn tap(&mut self, k: Key, _: f64) -> Result<bool> {
        if matches!(k, Key::Primary | Key::Food) {
            if let Some(f) = &self.after {
                self.frame = f.clone();
            }
        }
        self.events.push(json!(["tap", k.name()]));
        Ok(true)
    }
    fn alt_click(&mut self, (x, y): Point) -> Result {
        self.events.push(json!(["alt", x, y]));
        Ok(())
    }
    fn release(&mut self) {
        if !self.held.is_empty() {
            let mut released = vec!["cleanup"];
            released.extend(std::mem::take(&mut self.held));
            self.events.push(json!(released));
        }
    }
    fn log(&self, _: &str) {}
    fn classify(&mut self, _: &Frame, _: u8) -> Step {
        Step::Wait
    }
    fn journal(
        &mut self,
        frame: Option<&Frame>,
        progress: Option<&Value>,
        reward: Option<(Reward, bool)>,
    ) -> Result {
        if let Some((r, upgrade)) = reward {
            assert!(frame.is_some() && !upgrade);
            assert_eq!(progress.unwrap()["attempts"], 1);
            self.journal.push(r.name);
        }
        Ok(())
    }
}
#[test]
#[ignore = "requires local Python BEACH_ORACLE simulated controller traces"]
fn replay_events() {
    let dir = PathBuf::from(env::var_os("BEACH_ORACLE").unwrap());
    let sdk = PathBuf::from(env::var_os("MAAFW_BINARY_PATH").unwrap());
    ort::init_from(sdk.join("onnxruntime_maa.dll"))
        .unwrap()
        .commit();
    let rows: Vec<(String, String, Vec<Value>, u32, u32, u32)> =
        serde_json::from_slice(&fs::read(dir.join("final-events.json")).unwrap()).unwrap();
    let read = |s: &str| Rc::new(Frame(fs::read(dir.join(s)).unwrap(), ""));
    let blank = read("blank.frame");
    let yellow = read("yellow.frame");
    let mut errors = 0;
    for (name, code, events, attempts, frames, catches) in rows {
        let coast = name.starts_with("coast");
        let chase = name
            .strip_prefix("move")
            .or_else(|| name.strip_prefix("lost"))
            .map(|kind| {
                (
                    Detection {
                        id: kind.parse().unwrap(),
                        rect: [685., 210., 735., 250.],
                        score: 0.93,
                        warning: None,
                    },
                    name.starts_with("move"),
                )
            });
        let full = matches!(name.as_str(), "success" | "interrupt");
        let meal = matches!(
            name.as_str(),
            "meal" | "dim" | "disabled" | "missing" | "full" | "multi" | "low" | "forced"
        );
        let io = Replay {
            coast,
            chase,
            frame: if chase.is_some() {
                read("8.bgr")
            } else if coast {
                read(&format!("{name}.frame"))
            } else if full {
                read("equipped.frame")
            } else if meal {
                let text = match name.as_str() {
                    "multi" => "联机生机值已耗尽",
                    "low" | "forced" => "没有力气时无法使用工具",
                    _ => "",
                };
                Rc::new(Frame(
                    fs::read(dir.join(format!("{name}.frame"))).unwrap(),
                    text,
                ))
            } else {
                blank.clone()
            },
            after: if meal {
                Some(read("fed.frame"))
            } else {
                (full || coast).then(|| Rc::new(Frame(blank.0.clone(), "获得了青蟹")))
            },
            clock: 0.,
            events: vec![],
            held: Default::default(),
            journal: vec![],
            cancel: if name == "cancel" { 5 } else { usize::MAX },
            remaining: if chase.is_some() {
                6
            } else if coast && code == "stopped" {
                20
            } else if name == "interrupt" {
                2
            } else if name == "contour" {
                3
            } else {
                220
            },
        };
        let opts=Options::parse(&json!({"auto_eat":!matches!(name.as_str(),"disabled"|"low"),"contour_patrol":!full,"max_catches":1,"record_harvest":full,"continuous_patrol":matches!(name.as_str(),"wide"|"ring")})).unwrap();
        let mut r = Run::load(
            io,
            opts,
            Default::default(),
            &crate::test_support::resources(),
        )
        .unwrap();
        let output = full.then(|| tempfile::tempdir_in(&dir).unwrap());
        if let Some(tmp) = &output {
            r.begin_recording(tmp.path());
        }
        let result = if let Some((target, _)) = chase {
            r.pursue(target, r.io.frame.clone(), None, false, true, true)
        } else {
            match name.as_str() {
                _ if meal => r.status(&r.io.frame.clone(), false, false),
                _ if full || coast => r.execute(),
                "survey" | "wide" => r.survey(1, None).map(drop),
                "guard" | "cancel" => r
                    .guarded(
                        Walk {
                            forward: -1,
                            side: 0,
                        },
                        0.28,
                        false,
                    )
                    .map(drop),
                "equip" => r.equip(),
                "ring" => r.sweep(5400, 1.6, false, None).map(drop),
                "contour" => r.contour(),
                _ => r.pursue(
                    Detection {
                        id: name.parse().unwrap(),
                        rect: [615., 400., 665., 440.],
                        score: 0.93,
                        warning: None,
                    },
                    yellow.clone(),
                    None,
                    false,
                    true,
                    true,
                ),
            }
        };
        r.release();
        assert!(r.io.held.is_empty());
        let actual = match result {
            Ok(()) => "ok",
            Err(Stop::Stopped) => "stopped",
            Err(Stop::Rescan) => "rescan",
            Err(_) => "fail",
        };
        if let Some(tmp) = output {
            let status = if result.is_ok() {
                "completed"
            } else {
                "stopped"
            };
            r.checkpoint(status, "");
            let data = fs::read(tmp.path().join("cache/beachcombing-last-run.json")).unwrap();
            let meta: Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(meta["status"], status);
            assert_eq!(meta["pending"], attempts - catches);
            assert_eq!(meta["catches"], catches);
            assert_eq!(r.io.journal, vec!["青蟹"; catches as usize]);
            let file = tmp
                .path()
                .join("debug/beachcombing")
                .join(meta["screenshot"].as_str().unwrap());
            let screenshot = image::open(file).unwrap().into_rgb8();
            let [x, y, _, _] = maapetit_diagnostic_images::uid_cover_bounds(1280, 720).unwrap();
            assert_eq!(screenshot[(x, y)].0, [0; 3]);
        }
        if events != r.io.events
            || code != actual
            || catches != r.results.catches
            || attempts != r.results.attempts
            || frames != r.count.frames
        {
            let i = events
                .iter()
                .zip(&r.io.events)
                .take_while(|(a, b)| a == b)
                .count();
            eprintln!("mismatch {name} {code}/{result:?} attempts {attempts}/{} frames {frames}/{} at {i} expected {:?} got {:?}",r.results.attempts,r.count.frames,events.get(i..).unwrap().iter().take(4).collect::<Vec<_>>(),r.io.events[i..].iter().take(4).collect::<Vec<_>>());
            errors += 1
        }
    }
    assert_eq!(errors, 0);
}
