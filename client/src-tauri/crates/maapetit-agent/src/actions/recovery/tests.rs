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
    Star,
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
    star_result: Cell<Option<Result>>,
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
            star_result: Cell::default(),
            blank: vec![0; 1280 * 720 * 3],
        }
    }
    fn task(&self) -> Task<'_, Self> {
        Task {
            host: self,
            deadline: None,
            report: &|_, _| {},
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
        .as_chunks_mut::<3840>()
        .0
        .iter_mut()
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
    fn visit_code(&self, _: &impl Ui, _: &Code, report: impl Fn(visit::Kind, &str)) -> Result {
        self.record(Event::Star);
        report(visit::Kind::WaitingResponse, "等待对方回应");
        self.star_result.take().expect("unexpected star visit")
    }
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

#[test]
fn partial_scroll_measures_overlap_before_selecting_the_next_unvisited_card() {
    for delta in [0, 94, 245, 282, 660] {
        let mut reads = start();
        for i in 0..6 {
            reads.extend(card(i, 135 + i * 94, "对方已关闭访问权限"));
            reads.push(vec![]);
        }
        reads.extend(page(0));
        for _ in 0..if delta == 660 { 4 } else { 2 } {
            reads.extend(page(delta));
        }
        let mut expected = vec![135, 229, 323, 417, 511, 605];
        let success = matches!(delta, 94 | 245 | 282);
        if success {
            reads.extend(card(6, 699 - delta, "Esc 跳过"));
            expected.push(699 - delta);
        }
        let host = Replay::new(reads);
        assert_eq!(host.task().friends().is_ok(), success);
        assert_eq!(
            host.inputs()
                .iter()
                .filter_map(|c| match *c {
                    Command::Click((200, y)) => Some(y),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            expected
        );
        let events = host.events.borrow();
        let drags: Vec<_> = events
            .iter()
            .filter_map(|e| match *e {
                Event::Drag(a, b) => Some((a, b)),
                _ => None,
            })
            .collect();
        assert_eq!(drags, [(220, 502), (220, 502), (550, 268)]);
        assert!(host.reads.borrow().is_empty());
    }
}

#[test]
fn banner_offsets_the_first_card_but_never_anchors_an_empty_list() {
    let banner = || hit("支将在友呼列表中置顶显示", 218, 106);
    assert_eq!(cards::shift(&[banner()], &[banner()]), None);
    let mut reads = vec![tab(), tab()];
    for _ in 0..6 {
        let [title, mut rows] = page(-50);
        rows.insert(0, banner());
        reads.extend([title, rows]);
    }
    reads.extend(card(0, 185, "Esc Skip"));
    let host = Replay::new(reads);
    host.task().friends().unwrap();
    assert_eq!(host.inputs()[1], Command::Click((200, 185)));
}

#[test]
fn rejection_must_be_complete_and_clear_before_changing_friends() {
    for clear in [true, false] {
        let mut reads = start();
        reads.extend(card(0, 135, "访问请求已发出"));
        reads.push(vec![hit("拒绝", 530, 180), hit("正忙", 650, 180)]);
        let warning = || {
            vec![
                hit("联机玩家客户端版本不一致，", 530, 180),
                hit("无法进行多人游戏", 730, 180),
            ]
        };
        reads.push(warning());
        if clear {
            reads.extend([warning(), vec![]]);
            reads.extend(card(1, 229, ""));
            *reads.last_mut().unwrap() = vec![hit("Esc", 1130, 32), hit("跳过", 1180, 36)];
        } else {
            reads.extend((0..14).map(|_| warning()));
        }
        let host = Replay::new(reads);
        let logs = RefCell::new(Vec::new());
        let result = Task {
            report: &|_, s| logs.borrow_mut().push(s.to_owned()),
            ..host.task()
        }
        .friends();
        if clear {
            result.unwrap();
        } else {
            assert!(result.unwrap_err().contains("持续未消失"));
        }
        assert_eq!(host.inputs().contains(&Command::Click((200, 229))), clear);
        assert_eq!(
            logs.borrow()
                .iter()
                .filter(|s| s.contains("正在等待回应"))
                .count(),
            1
        );
    }
}

#[test]
fn ambiguous_prompts_timeout_without_resubmitting_or_confirming() {
    let mut reads = start();
    reads.extend(card(0, 135, "访问请求已发出"));
    reads.extend((0..300).map(|_| vec![hit("Esc", 1120, 138), hit("跳过", 1180, 32)]));
    let host = Replay::new(reads);
    assert!(host
        .task()
        .friends()
        .unwrap_err()
        .contains("等待拜访结果超时"));
    assert_eq!(host.inputs().len(), 4);
    assert_eq!(host.inputs().last(), Some(&Command::Click((1117, 480))));
    let reads = (0..24)
        .map(|_| vec![hit("确认退出游戏吗？", 620, 330), hit("确认", 768, 448)])
        .collect();
    let host = Replay::new(reads);
    host.doors.borrow_mut().push_back(Some((798, 41)));
    assert!(host.task().home().unwrap_err().contains("确认回家"));
    assert_eq!(host.inputs(), [Command::AltClick((798, 41))]);
}

#[test]
fn cancellation_during_ocr_and_expiry_during_a_request_block_further_input() {
    let host = Replay::new(vec![vec![
        hit("活动中心", 351, 260),
        hit("星湾", 439, 372),
        hit("友呼", 347, 372),
    ]]);
    host.cancel_on_read.set(true);
    assert!(host.task().friends().is_err());
    assert!(host.inputs().is_empty());

    let mut reads = start();
    reads.extend(card(0, 135, "访问请求已发出"));
    reads.push(vec![hit("Esc 跳过", 1170, 40)]);
    let host = Replay::new(reads);
    // Three settled clicks, two drags with stable checks, then 100ms of polling.
    let until = host.now() + Duration::from_millis(3 * 650 + 2 * (350 + 180) + 100);
    let task = Task {
        deadline: Some(until),
        ..host.task()
    };
    assert!(task.recover(None, &DEFAULT_ROUTE, true).is_err());
    assert_eq!(host.now(), until);
    assert_eq!(host.inputs().len(), 4);
    assert_eq!(host.reads.borrow().len(), 1);
}

#[test]
fn unknown_entry_and_stuck_visitors_never_scroll() {
    let host = Replay::new(vec![vec![hit("星空好友", 340, 300)]]);
    host.main.borrow_mut().push_back(false);
    assert!(host.task().friends().is_err());
    assert!(host.inputs().is_empty());
    let mut host = Replay::new((0..10).map(|_| tab()).collect());
    paint(&mut host.blank, [66, 25, 144, 30], [80, 190, 235]);
    assert!(host.task().friends().unwrap_err().contains("未确认切到"));
    assert_eq!(host.inputs(), [Command::Click((338, 42)); 3]);
    assert!(!host
        .events
        .borrow()
        .iter()
        .any(|e| matches!(e, Event::Drag(..))));
}

#[test]
fn ambiguous_markers_cannot_be_overridden_by_a_light_background() {
    let mut host = Replay::new(vec![]);
    for bgr in [[207, 226, 228], [184, 175, 107]] {
        paint(&mut host.blank, [130, 309, 195, 78], bgr);
        paint(&mut host.blank, [130, 330, 195, 8], [0; 3]);
        assert_eq!(host.task().selection(), Ok(Some(348)));
    }
    paint(&mut host.blank, [23, 421, 13, 20], [20, 200, 245]);
    assert_eq!(host.task().selection(), Ok(Some(431)));
    paint(&mut host.blank, [23, 338, 13, 20], [20, 200, 245]);
    assert_eq!(host.task().selection(), Ok(None));
}

fn ready_home() -> Replay {
    let mut reads = vec![vec![hit("确认回家吗?", 634, 335), hit("确认", 768, 448)]];
    reads.extend((0..4).map(|_| vec![]));
    let host = Replay::new(reads);
    host.doors
        .borrow_mut()
        .extend([Some((798, 41)), None, None, None, None]);
    host.main.borrow_mut().extend([true; 4]);
    host.star_result.set(Some(Ok(())));
    host
}

#[test]
fn star_failure_is_terminal_and_success_runs_only_the_configured_route() {
    let params=plan(r#"{"use_star_code":true,"star_code":"ABCD1234","movements":[["left",1.25],["wait",0.01],["off","bad"]]}"#).unwrap();
    for success in [false, true] {
        let host = ready_home();
        if !success {
            host.star_result.set(Some(Err("拒绝")));
        }
        let waiting = Cell::new(false);
        let outcome = Task {
            report: &|kind, text| {
                assert!(!text.contains("ABCD1234"));
                if kind == Some(visit::Kind::WaitingResponse) {
                    waiting.set(true);
                }
            },
            ..host.task()
        }
        .recover(params.code.as_ref(), &params.steps, false);
        assert!(waiting.get());
        if success {
            outcome.unwrap();
            assert_eq!(
                host.inputs(),
                [
                    Command::AltClick((798, 41)),
                    Command::Click((768, 448)),
                    Command::Hold(b'A', 1250)
                ]
            );
            assert_eq!(
                host.events.borrow().last(),
                Some(&Event::Input(Command::Wait, 10))
            );
        } else {
            assert_eq!(outcome, Err("拒绝"));
            assert_eq!(*host.events.borrow(), [Event::Star]);
        }
    }
}

#[test]
fn only_explicit_coast_recovery_turns_and_expiry_releases_the_last_hold() {
    let code = Code::parse("ABCD1234").unwrap();
    for expire in [false, true] {
        let host = ready_home();
        let deadline = expire.then(|| host.now() + Duration::from_millis(650 * 2 + 350 * 3 + 400));
        let task = Task {
            deadline,
            ..host.task()
        };
        assert_eq!(task.recover(Some(&code), &[], true).is_ok(), !expire);
        if expire {
            assert_eq!(host.inputs()[2..], [Command::Hold(b'W', 400)]);
        } else {
            assert_eq!(host.inputs()[2], Command::Hold(b'W', 1000));
            assert_eq!(host.inputs()[3..], [Command::Turn(240, 0); 3]);
        }
    }
}

#[test]
fn repeated_rejections_end_after_thirty_requests_without_reusing_rows() {
    let mut reads = start();
    let mut offset = 0;
    let mut points = Vec::new();
    for n in 0..30 {
        let base = 135 + 94 * n;
        if base - offset > 611 {
            reads.extend(page(offset));
            offset += 282;
            reads.extend(page(offset));
            reads.extend(page(offset));
        }
        points.push(base - offset);
        reads.extend(card(n, base - offset, "目标星球主人正忙，没有回应拜访请求"));
        if n != 29 {
            reads.push(vec![]);
        }
    }
    let host = Replay::new(reads);
    assert!(host.task().friends().unwrap_err().contains("次数上限"));
    let selected = host
        .inputs()
        .into_iter()
        .filter_map(|c| match c {
            Command::Click((200, y)) => Some(y),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(selected, points);
    assert!(host.reads.borrow().is_empty());
}
