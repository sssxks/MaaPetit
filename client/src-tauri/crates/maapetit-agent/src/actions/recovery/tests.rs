use super::*;
use maa_framework::common::Rect;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
};

type Hits = Vec<TextHit>;

fn hit(text: &str, x: i32, y: i32) -> TextHit {
    TextHit {
        text: text.to_owned(),
        rect: Rect {
            x: x - 5,
            y: y - 5,
            width: 10,
            height: 10,
        },
        score: 1.,
    }
}
fn tab() -> Hits {
    vec![hit("星空好友", 338, 42)]
}
fn page(offset: i32) -> [Hits; 2] {
    [
        tab(),
        (0..36)
            .map(|i| hit(&format!("好友{i}"), 159, 130 + 94 * i - offset))
            .collect(),
    ]
}
fn start() -> Vec<Hits> {
    let mut reads = vec![tab(), tab()];
    for _ in 0..6 {
        reads.extend(page(0));
    }
    reads
}
fn card(index: i32, y: i32, status: &str) -> [Hits; 5] {
    [
        tab(),
        vec![hit(&format!("好友{index}"), 159, y - 5)],
        vec![hit("互动", 1161, 664)],
        vec![hit("拜访星球", 1117, 480)],
        vec![hit(status, 1170, 40)],
    ]
}

#[derive(Debug, PartialEq)]
enum Event {
    Capture,
    Read(Roi),
    Main,
    Door,
    Input(Command, u64),
    Drag(i32, i32),
}

struct Replay {
    now: Cell<Instant>,
    reads: RefCell<VecDeque<Hits>>,
    events: RefCell<Vec<Event>>,
    main: RefCell<VecDeque<bool>>,
    doors: RefCell<VecDeque<Option<Point>>>,
    selected: Cell<Option<i32>>,
    stopped: Cell<bool>,
    cancel_on_read: Cell<bool>,
    fail: Cell<Option<Command>>,
    blank: Vec<u8>,
}

impl Replay {
    fn new(reads: Vec<Hits>) -> Self {
        Self {
            now: Cell::new(Instant::now()),
            reads: RefCell::new(reads.into()),
            events: RefCell::default(),
            main: RefCell::default(),
            doors: RefCell::default(),
            selected: Cell::default(),
            stopped: Cell::default(),
            cancel_on_read: Cell::default(),
            fail: Cell::default(),
            blank: vec![0; 1280 * 720 * 3],
        }
    }
    fn task(&self) -> Task<'_, Self> {
        Task {
            host: self,
            deadline: None,
            report: &|_| {},
        }
    }
    fn inputs(&self) -> Vec<Command> {
        self.events
            .borrow()
            .iter()
            .filter_map(|e| match *e {
                Event::Input(Command::Wait, _) => None,
                Event::Input(c, _) => Some(c),
                _ => None,
            })
            .collect()
    }
    fn record(&self, e: Event) {
        self.events.borrow_mut().push(e);
    }
}

struct Shot<'a> {
    host: &'a Replay,
    pixels: std::borrow::Cow<'a, [u8]>,
}
fn paint(pixels: &mut [u8], [x, y, w, h]: Roi, bgr: [u8; 3]) {
    for row in pixels
        .chunks_exact_mut(3840)
        .skip(y as usize)
        .take(h as usize)
    {
        row.as_chunks_mut::<3>().0[x as usize..(x + w) as usize].fill(bgr);
    }
}
impl Screen for Shot<'_> {
    fn read(&self, roi: Roi) -> Result<Hits> {
        self.host.record(Event::Read(roi));
        if self.host.cancel_on_read.get() {
            self.host.stopped.set(true);
        }
        self.host
            .reads
            .borrow_mut()
            .pop_front()
            .ok_or("unexpected OCR")
    }
    fn masked_read(&self, _: [usize; 4], _: Roi) -> Result<Hits> {
        panic!("unexpected code panel")
    }
    fn locate(&self, _: &str, _: Roi, _: f64) -> Option<Point> {
        panic!("unexpected template")
    }
    fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}
impl Ui for Replay {
    type Screen<'a> = Shot<'a>;
    fn capture(&self) -> Result<Shot<'_>> {
        self.record(Event::Capture);
        let mut shot = Shot {
            host: self,
            pixels: std::borrow::Cow::Borrowed(&self.blank),
        };
        if let Some(y) = self.selected.get() {
            paint(shot.pixels.to_mut(), [23, y - 10, 12, 20], [20, 200, 245]);
        }
        Ok(shot)
    }
    fn perform(&self, c: Command, delay: u64) -> Result {
        self.record(Event::Input(c, delay));
        if self.fail.get() == Some(c) {
            return Err("input failed");
        }
        if let Command::Click((200, y)) = c {
            self.selected.set(Some(y));
        }
        let held = if let Command::Hold(_, ms) = c { ms } else { 0 };
        self.now
            .set(self.now.get() + Duration::from_millis(delay + held));
        Ok(())
    }
}
impl Host for Replay {
    fn send(&self, command: Command, delay: u64, _: Option<Instant>) -> Result {
        self.perform(command, delay)
    }
    fn stopped(&self) -> bool {
        self.stopped.get()
    }
    fn now(&self) -> Instant {
        self.now.get()
    }
    fn main<'a>(&'a self, _: &Shot<'a>) -> Result<bool> {
        self.record(Event::Main);
        Ok(self.main.borrow_mut().pop_front().expect("unexpected HUD"))
    }
    fn door<'a>(&'a self, _: &Shot<'a>) -> Option<Point> {
        self.record(Event::Door);
        self.doors
            .borrow_mut()
            .pop_front()
            .expect("unexpected door")
    }
    fn drag(&self, from: i32, to: i32, _: Option<Instant>) -> Result {
        self.record(Event::Drag(from, to));
        self.selected.set(None);
        Ok(())
    }
}

#[test]
fn options_are_checked_before_visiting_and_disabled_fields_are_ignored() {
    for raw in [
        "[]",
        "{",
        r#"{"use_star_code":"false"}"#,
        r#"{"use_star_code":true,"star_code":"12345678"}"#,
        r#"{"custom_movement":null}"#,
        r#"{"movements":[["forward",1],["left","30.01"]]}"#,
    ] {
        assert!(plan(raw).is_err());
    }
    assert_eq!(plan("{}").unwrap().steps, DEFAULT_ROUTE);
    let disabled =
        plan(r#"{"star_code":"ABCD1234","custom_movement":false,"movements":"bad"}"#).unwrap();
    assert!(disabled.code.is_none() && disabled.steps.is_empty());
    let custom=plan(r#"{"use_star_code":true,"star_code":" usa-abcd1234 ","movements":"[[\"off\",\"bad\"],[\"wait\",0.01],[\"left\",30]]"}"#).unwrap();
    assert!(custom.code.is_some());
    assert_eq!(
        custom.steps,
        [
            Step::Wait(Duration::from_millis(10)),
            Step::Hold(b'A', Duration::from_secs(30))
        ]
    );
}

#[test]
fn full_route_requires_a_stable_home_and_stops_on_failed_hold() {
    for fail in [false, true] {
        let mut reads = start();
        reads.extend(card(0, 135, "Esc 跳過"));
        reads.extend([
            vec![hit("确认", 768, 448)],
            vec![hit("确认回家吗？", 634, 335), hit("确认", 768, 448)],
            vec![hit("确认回家吗", 634, 335)],
        ]);
        reads.extend((0..6).map(|_| vec![]));
        let host = Replay::new(reads);
        host.main
            .borrow_mut()
            .extend([true, true, true, false, true, true, true, true]);
        let door = Some((798, 41));
        host.doors
            .borrow_mut()
            .extend([None, door, door, None, None, None, None, None]);
        if fail {
            host.fail.set(Some(Command::Hold(b'D', 700)));
        }
        assert_eq!(
            host.task().recover(None, &DEFAULT_ROUTE, false).is_ok(),
            !fail
        );
        let expected = [
            Command::Click((338, 42)),
            Command::Click((200, 135)),
            Command::Click((1161, 664)),
            Command::Click((1117, 480)),
            Command::Key(27),
            Command::AltClick((798, 41)),
            Command::Click((768, 448)),
            Command::Hold(b'S', 2000),
            Command::Hold(b'D', 700),
            Command::Hold(b'S', 2500),
            Command::Hold(b'D', 2000),
        ];
        assert_eq!(host.inputs(), expected[..if fail { 9 } else { 11 }]);
        assert!(
            host.main.borrow().is_empty()
                && host.doors.borrow().is_empty()
                && host.reads.borrow().is_empty()
        );
    }
}
