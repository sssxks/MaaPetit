//! Replay OCR observations at each input boundary without a game window.
use super::{
    events, mail,
    Command::{self, Click, Key, Wait},
    Point, Rect, Result, Roi, Screen, TextHit, Ui,
};
use std::cell::Cell;

type Label = (&'static str, i32, i32);
#[derive(Clone, Copy)]
struct Snapshot(&'static [Label]);
impl Screen for Snapshot {
    fn read(&self, [left, top, width, height]: Roi) -> Result<Vec<TextHit>> {
        Ok(self
            .0
            .iter()
            .filter(|&&(_, x, y)| {
                (left..left + width).contains(&x) && (top..top + height).contains(&y)
            })
            .map(|&(text, x, y)| TextHit {
                text: text.into(),
                rect: Rect {
                    x: x - 10,
                    y: y - 5,
                    width: 20,
                    height: 10,
                },
                score: 1.0,
            })
            .collect())
    }
    fn locate(&self, _: &str, _: Roi, _: f64) -> Option<Point> {
        None
    }
    fn pixels(&self) -> &[u8] {
        &[]
    }
}

struct Replay<'a> {
    steps: &'a [(Snapshot, Command)],
    index: Cell<usize>,
    last: Snapshot,
}
impl<'a> Replay<'a> {
    fn new(steps: &'a [(Snapshot, Command)], last: Snapshot) -> Self {
        Self {
            steps,
            index: Cell::new(0),
            last,
        }
    }
    fn complete(&self) {
        assert_eq!(self.index.get(), self.steps.len());
    }
}
impl Ui for Replay<'_> {
    type Screen<'a>
        = Snapshot
    where
        Self: 'a;
    fn capture(&self) -> Result<Snapshot> {
        Ok(self
            .steps
            .get(self.index.get())
            .map_or(self.last, |step| step.0))
    }
    fn perform(&self, command: Command, _: u64) -> Result {
        let n = self.index.get();
        let Some(step) = self.steps.get(n) else {
            panic!("unexpected input {command:?}");
        };
        assert_eq!(command, step.1, "input {n}");
        self.index.set(n + 1);
        Ok(())
    }
}

const HUD: Snapshot = Snapshot(&[("背包", 1200, 40)]);
const PHONE: Snapshot = Snapshot(&[("星订单", 210, 210)]);
const REWARD: Snapshot = Snapshot(&[("点击屏幕继续", 640, 635)]);
const MAIL: Snapshot = Snapshot(&[
    ("飛件箱", 90, 34),
    ("日常飛件", 120, 80),
    ("系統飛件", 320, 80),
    ("一鍵領取", 300, 650),
    ("刪除已讀", 95, 650),
]);

#[test]
fn delayed_phone_then_both_tabs_without_deletion() {
    let replay = Replay::new(
        &[
            (HUD, Key(27)),
            (Snapshot(&[]), Wait),
            (Snapshot(&[]), Wait),
            (PHONE, Click((368, 615))),
            (MAIL, Click((120, 80))),
            (MAIL, Click((300, 650))),
            (REWARD, Click((640, 675))),
            (MAIL, Click((320, 80))),
            (MAIL, Click((300, 650))),
            (MAIL, Key(27)),
            (PHONE, Key(27)),
        ],
        HUD,
    );
    mail::claim(&replay, "{}").unwrap();
    replay.complete();
}

#[test]
fn deletion_needs_opt_in_and_visible_controls() {
    const SECOND: Snapshot = Snapshot(&[("パフポスト", 100, 40), ("一括受取", 292, 652)]);
    let replay = Replay::new(
        &[
            (MAIL, Click((120, 80))),
            (MAIL, Click((300, 650))),
            (MAIL, Click((95, 650))),
            (
                Snapshot(&[("是否删除所有已读飞件", 640, 340), ("确认", 751, 461)]),
                Click((751, 461)),
            ),
            (MAIL, Click((320, 80))),
            (SECOND, Click((292, 652))),
            (SECOND, Key(27)),
        ],
        HUD,
    );
    mail::claim(&replay, r#"{"delete_read_mail":true}"#).unwrap();
    replay.complete();
}

#[test]
fn unrelated_confirmation_aborts_deletion() {
    let replay = Replay::new(
        &[
            (MAIL, Click((120, 80))),
            (MAIL, Click((300, 650))),
            (MAIL, Click((95, 650))),
        ],
        Snapshot(&[("购买", 660, 325), ("确认", 751, 461)]),
    );
    assert!(mail::claim(&replay, r#"{"delete_read_mail":true}"#).is_err());
    replay.complete();
}

#[test]
fn abort_if_mail_disappears_before_claim() {
    let replay = Replay::new(&[(MAIL, Click((120, 80)))], HUD);
    assert!(mail::claim(&replay, "{}").is_err());
    replay.complete();
}

#[test]
fn event_rewards_ignore_purchase_and_exchange_buttons() {
    const LIST: Snapshot =
        Snapshot(&[("活动中心", 90, 45), ("签到", 135, 258), ("签到", 180, 259)]);
    const ACTIVE: Snapshot = Snapshot(&[
        ("活动中心", 90, 45),
        ("购买领取", 475, 390),
        ("交換して一括受取", 500, 420),
        ("購入して受け取る", 550, 460),
        ("報酬を受け取る", 860, 545),
    ]);
    const DONE: Snapshot = Snapshot(&[
        ("活动中心", 90, 45),
        ("受取済み", 610, 400),
        ("報酬受取条件", 600, 350),
    ]);
    let replay = Replay::new(
        &[
            (HUD, Key(113)),
            (LIST, Click((135, 258))),
            (ACTIVE, Click((860, 545))),
            (REWARD, Click((640, 675))),
            (DONE, Click((152, 108))),
            (LIST, Key(27)),
        ],
        HUD,
    );
    events::claim(&replay).unwrap();
    replay.complete();
}
