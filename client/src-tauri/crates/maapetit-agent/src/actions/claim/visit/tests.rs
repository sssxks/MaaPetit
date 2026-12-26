use super::super::{Rect, TextHit};
use super::*;
use std::cell::{Cell, RefCell};

struct Shot {
    bgr: Vec<u8>,
    toast: &'static str,
}

fn canvas() -> Shot {
    Shot {
        bgr: vec![210; 1280 * 720 * 3],
        toast: "",
    }
}

fn place(shot: &mut Shot, name: &str, x: usize, y: usize, invert: bool) {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource/image/ui");
    let icon = image::open(root.join(format!("{name}.png")))
        .unwrap()
        .into_rgba8();
    for (dx, dy, p) in icon.enumerate_pixels() {
        let i = ((y + dy as usize) * 1280 + x + dx as usize) * 3;
        let [r, g, b, a] = p.0;
        if a > 0 {
            shot.bgr[i..i + 3]
                .copy_from_slice(&[b, g, r].map(|v| if invert { 255 - v } else { v }));
        }
    }
}

fn screen(n: usize, enabled: bool) -> Shot {
    let mut shot = canvas();
    place(&mut shot, "star_code_paste", 824, 314, false);
    place(&mut shot, "star_code_use", 500, 157, false);
    place(&mut shot, "star_code_visit", 608, 472, enabled);
    for x in [505, 542, 578, 615, 659, 695, 732, 768].into_iter().take(n) {
        for y in 328..347 {
            let i = (y * 1280 + x - 4) * 3;
            shot.bgr[i..i + 24].fill(55);
        }
    }
    shot
}

impl Screen for Shot {
    fn read(&self, _: Roi) -> Result<Vec<TextHit>> {
        panic!("private frame passed to OCR")
    }
    fn masked_read(&self, bounds: [usize; 4], _: Roi) -> Result<Vec<TextHit>> {
        assert_eq!(bounds, [365, 280, 930, 406]);
        Ok(vec![TextHit {
            text: self.toast.to_owned(),
            rect: Rect {
                x: 1010,
                y: 50,
                width: 80,
                height: 22,
            },
            score: 0.99,
        }])
    }
    fn locate(&self, _: &str, _: Roi, _: f64) -> Option<Point> {
        panic!("private frame passed to template recognition")
    }
    fn pixels(&self) -> &[u8] {
        &self.bgr
    }
}

struct Recognition {
    body: &'static str,
    prefix: &'static str,
}
impl LineReader for Recognition {
    fn read(&mut self, line: &GrayImage) -> Option<String> {
        match line.height() {
            28 => Some(self.body.to_owned()),
            36 => Some(self.prefix.to_owned()),
            _ => None,
        }
    }
}

struct Game {
    occupied: Cell<usize>,
    presses: RefCell<Vec<u8>>,
    submitted: Cell<bool>,
    outcome: &'static str,
    enabled: bool,
}
impl Game {
    fn new(outcome: &'static str) -> Self {
        Self {
            occupied: Cell::new(2),
            presses: RefCell::new(Vec::new()),
            submitted: Cell::new(false),
            outcome,
            enabled: true,
        }
    }
    fn request(&self, body: &'static str, prefix: &'static str) -> Result {
        let code = Code::parse("usa-abcd1234").unwrap();
        submit(
            self,
            &code,
            &mut Recognition { body, prefix },
            &|_, _| {},
            0,
        )
    }
}
impl Ui for Game {
    type Screen<'a> = Shot;
    fn capture(&self) -> Result<Shot> {
        if self.submitted.get() {
            let mut shot = canvas();
            shot.toast = self.outcome;
            Ok(shot)
        } else {
            let n = self.occupied.get();
            Ok(screen(n, n == 8 && self.enabled))
        }
    }
    fn perform(&self, command: Command, _: u64) -> Result {
        match command {
            Command::Click((505, 339)) => {}
            Command::Character(ch) => {
                assert!(!self.submitted.get());
                self.presses.borrow_mut().push(ch);
                self.occupied.set(self.occupied.get() + 1);
            }
            Command::Key(8) => self.occupied.set(self.occupied.get() - 1),
            Command::Click((640, 487)) => {
                assert_eq!(self.occupied.get(), 8);
                assert!(!self.submitted.replace(true));
            }
            Command::Key(27) => assert_eq!(self.outcome, "Esc 跳過"),
            Command::Wait if !self.submitted.get() => {}
            _ => panic!("unexpected input {command:?}"),
        }
        Ok(())
    }
}

#[test]
fn codes_reject_uids_and_unrecognized_prefixes() {
    for text in [
        "12345678",
        "USA-12345678",
        "ABC1234",
        "QWER1234!",
        "US-ABCD1234",
        "ASIA ABCD1234",
        "a12a-234",
    ] {
        assert!(Code::parse(text).is_none());
    }
    let parsed = Code::parse("  ＴＨＭ－ａｂＣＤ１２３４ ").unwrap();
    assert_eq!(parsed.region.as_deref(), Some("THM-"));
    assert_eq!(parsed.body, *b"ABCD1234");
}

#[test]
fn verifies_region_and_body_before_one_submission() {
    let game = Game::new("Esc 跳過");
    game.request("ABCD1234", "U SA -").unwrap();
    assert!(game.submitted.get());
    assert_eq!(game.presses.borrow().as_slice(), b"ABCD1234");
}

#[test]
fn unexpected_region_never_changes_existing_row() {
    let game = Game::new("");
    assert!(game.request("ABCD1234", "EUR-").is_err());
    assert_eq!(game.occupied.get(), 2);
    assert!(game.presses.borrow().is_empty());
}

#[test]
fn disabled_or_wrong_row_never_submits() {
    let mut game = Game::new("");
    assert!(game.request("ABCD1235", "USA-").is_err());
    game.enabled = false;
    assert!(game.request("ABCD1234", "USA-").is_err());
    assert!(!game.submitted.get());
}

#[test]
fn rejection_is_terminal() {
    let game = Game::new("该星球正在建设中，暂时无法拜访");
    assert_eq!(game.request("ABCD1234", "USA-"), Err("目标星球正在建设中"));
    assert!(game.submitted.get());
}

#[test]
fn ignores_dimmed_door_behind_dialogs() {
    let mut shot = canvas();
    place(&mut shot, "return_home", 825, 22, false);
    assert!(panel::home(&shot));
    assert_eq!(panel::home_point(&shot), Some((850, 45)));
    for v in &mut shot.bgr {
        *v /= 2;
    }
    assert!(!panel::home(&shot));
    assert_eq!(panel::home_point(&shot), None);
}

#[test]
fn slight_brightness_shift_does_not_enable_a_disabled_button() {
    let mut shot = screen(8, false);
    for v in &mut shot.bgr {
        *v = v.saturating_sub(10);
    }
    let mut reader = Recognition {
        body: "ABCD1234",
        prefix: "USA-",
    };
    let panel = Panel::detect(&shot, &mut reader).unwrap();
    assert!(!panel.ready(
        &panel.row(&shot),
        &mut reader,
        &Code::parse("USA-ABCD1234").unwrap()
    ));
}

#[test]
fn pending_request_does_not_count_old_return_home_icon_as_arrival() {
    struct Reply(Cell<usize>);
    impl Ui for Reply {
        type Screen<'a> = Shot;
        fn capture(&self) -> Result<Shot> {
            let mut shot = canvas();
            place(&mut shot, "return_home", 825, 22, false);
            shot.toast = match self.0.get() {
                0 | 1 => "拜访请求已发送",
                2 => "对方已关闭访问权限",
                _ => panic!("expected terminal rejection"),
            };
            Ok(shot)
        }
        fn perform(&self, cmd: Command, _: u64) -> Result {
            assert!(matches!(cmd, Command::Wait));
            self.0.set(self.0.get() + 1);
            Ok(())
        }
    }
    let events = RefCell::new(Vec::new());
    let result = status::arrival(
        &Reply(Cell::new(0)),
        &mut Recognition {
            body: "",
            prefix: "",
        },
        &|kind, _| events.borrow_mut().push(kind),
    );
    assert_eq!(result, Err("目标星球未开放访问"));
    assert_eq!(events.into_inner(), [status::Kind::WaitingResponse]);
}

#[test]
fn recovery_only_backs_out_before_entering_multiplayer() {
    struct Nested {
        attempts: Cell<u8>,
        menu: bool,
        entered: Cell<bool>,
    }
    impl Ui for Nested {
        type Screen<'a> = Shot;
        fn capture(&self) -> Result<Shot> {
            let mut shot = canvas();
            if self.menu && self.attempts.get() == 2 && !self.entered.get() {
                place(&mut shot, "multiplayer_entry", 100, 16, false);
            }
            Ok(shot)
        }
        fn perform(&self, c: Command, delay: u64) -> Result {
            match c {
                Command::Action("menu") => {
                    assert!(!self.entered.get());
                    assert_eq!(delay, 650);
                    self.attempts.set(self.attempts.get() + 1);
                }
                Command::AltClick(_) if self.menu => assert!(!self.entered.replace(true)),
                Command::Wait => {}
                _ => panic!("unexpected {c:?}"),
            }
            Ok(())
        }
    }
    for menu in [false, true] {
        let host = Nested {
            attempts: Cell::default(),
            menu,
            entered: Cell::default(),
        };
        let mut reader = Recognition {
            body: "",
            prefix: "",
        };
        assert!(open(&host, &mut reader, 3).is_err());
        assert_eq!(host.entered.get(), menu);
        assert_eq!(host.attempts.get(), if menu { 2 } else { 3 });
    }
}
