//! Replay OCR observations at each input boundary without a game window.
use super::{
    events, mail,
    Command::{self, Click, Key, Wait},
    Point, Rect, Result, Roi, Screen, TextHit, Ui,
};
use std::{cell::Cell, sync::LazyLock};

type Label = (&'static str, i32, i32);
#[derive(Clone, Copy)]
pub(super) struct Snapshot(
    pub(super) &'static [Label],
    pub(super) Option<&'static LazyLock<Vec<u8>>>,
);
impl Snapshot {
    pub(super) const fn text(labels: &'static [Label]) -> Self {
        Self(labels, None)
    }
}
impl Screen for Snapshot {
    #[cfg(windows)]
    fn masked_read(
        &self,
        [left, top, right, bottom]: [usize; 4],
        roi: Roi,
    ) -> Result<Vec<TextHit>> {
        Ok(self
            .read(roi)?
            .into_iter()
            .filter(|hit| {
                let (x, y) = super::center(hit.rect);
                !(left..right).contains(&(x as usize)) || !(top..bottom).contains(&(y as usize))
            })
            .collect())
    }
    fn read(&self, [left, top, width, height]: Roi) -> Result<Vec<TextHit>> {
        Ok(self
            .0
            .iter()
            .filter(|&&(_, x, y)| {
                (left..left + width).contains(&x) && (top..top + height).contains(&y)
            })
            .filter(|&&(text, _, _)| !text.ends_with(".png"))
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
    fn locate(&self, name: &str, [x, y, w, h]: Roi, _: f64) -> Option<Point> {
        self.0.iter().find_map(|&(template, a, b)| {
            (template == name && (x..x + w).contains(&a) && (y..y + h).contains(&b))
                .then_some((a, b))
        })
    }
    fn pixels(&self) -> &[u8] {
        self.1.map_or(&[], |data| data.as_slice())
    }
}

pub(super) struct Replay {
    steps: Vec<(Snapshot, Command)>,
    index: Cell<usize>,
    last: Snapshot,
}
impl Replay {
    pub(super) fn new(steps: &[(Snapshot, Command)], last: Snapshot) -> Self {
        Self {
            steps: steps.to_vec(),
            index: Cell::new(0),
            last,
        }
    }
    pub(super) fn complete(&self) {
        assert_eq!(self.index.get(), self.steps.len());
    }
}
impl Ui for Replay {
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

const HUD: Snapshot = Snapshot::text(&[("背包", 1200, 40)]);
const PHONE: Snapshot = Snapshot::text(&[("星订单", 210, 210)]);
const REWARD: Snapshot = Snapshot::text(&[("点击屏幕继续", 640, 635)]);
const MAIL: Snapshot = Snapshot::text(&[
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
            (HUD, Command::Action("phone")),
            (Snapshot::text(&[]), Wait),
            (Snapshot::text(&[]), Wait),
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
    const SECOND: Snapshot = Snapshot::text(&[("パフポスト", 100, 40), ("一括受取", 292, 652)]);
    let replay = Replay::new(
        &[
            (MAIL, Click((120, 80))),
            (MAIL, Click((300, 650))),
            (MAIL, Click((95, 650))),
            (
                Snapshot::text(&[("是否删除所有已读飞件", 640, 340), ("确认", 751, 461)]),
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
        Snapshot::text(&[("购买", 660, 325), ("确认", 751, 461)]),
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
        Snapshot::text(&[("活动中心", 90, 45), ("签到", 135, 258), ("签到", 180, 259)]);
    const ACTIVE: Snapshot = Snapshot::text(&[
        ("活动中心", 90, 45),
        ("购买领取", 475, 390),
        ("交換して一括受取", 500, 420),
        ("購入して受け取る", 550, 460),
        ("報酬を受け取る", 860, 545),
    ]);
    const DONE: Snapshot = Snapshot::text(&[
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

fn gifts(markers: &[(Point, u32)]) -> Vec<u8> {
    let mut data = vec![48; 1280 * 720 * 3];
    for &(point, side) in markers {
        super::markers::paste(&mut data, point, side);
    }
    data
}

#[test]
fn gift_badges_and_chests_have_distinct_centers() {
    static ART: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let mut data = gifts(&[((615, 200), 20), ((520, 628), 18), ((1120, 200), 41)]);
        for row in data
            .as_chunks_mut::<{ 1280 * 3 }>()
            .0
            .iter_mut()
            .skip(430)
            .take(60)
        {
            for pixel in row.as_chunks_mut::<3>().0.iter_mut().skip(300).take(300) {
                *pixel = [40, 100, 220];
            }
        }
        data
    });
    let page = Snapshot(&[], Some(&ART));
    assert_eq!(
        super::markers::badges(&page, [10, 80, 1250, 620], 0.76),
        [(625, 210), (529, 637)]
    );
    assert_eq!(
        super::markers::chests(&page, [1100, 82, 130, 540]),
        [(1140, 220)]
    );
}

#[test]
fn footprints_visits_permanent_before_daily_orbit() {
    const DAILY: Snapshot = Snapshot::text(&[
        ("足迹手册", 100, 38),
        ("常驻", 150, 35),
        ("每日", 290, 35),
        ("今日已走过星球", 300, 210),
    ]);
    const PAGE: Snapshot =
        Snapshot::text(&[("足迹手册", 100, 38), ("每日", 290, 35), ("领取", 940, 278)]);
    const EMPTY: Snapshot = Snapshot::text(&[("足迹手册", 100, 38), ("每日", 290, 35)]);
    static ORBIT: LazyLock<Vec<u8>> = LazyLock::new(|| gifts(&[((1040, 460), 20)]));
    let replay = Replay::new(
        &[
            (HUD, Key(b'L')),
            (DAILY, Click((150, 35))),
            (PAGE, Click((940, 278))),
            (REWARD, Click((640, 675))),
            (PAGE, Click((940, 278))),
            (REWARD, Click((640, 675))),
            (EMPTY, Click((290, 35))),
            (Snapshot(DAILY.0, Some(&ORBIT)), Click((1006, 506))),
            (REWARD, Click((640, 675))),
            (DAILY, Wait),
            (DAILY, Wait),
            (DAILY, Key(27)),
        ],
        HUD,
    );
    super::footprints::claim(&replay).unwrap();
    replay.complete();
    #[cfg(windows)]
    {
        let second = Replay::new(&replay.steps, HUD);
        let result = super::check_footprints(&second, &HUD, true).unwrap();
        let super::FootprintVisit::Returned(counts) = result else {
            panic!("missed daily check")
        };
        assert_eq!((counts.permanent, counts.daily), (2, 1));
        second.complete();
    }
}

#[test]
fn encyclopedia_returns_from_value_rewards_to_the_badged_category() {
    static DESK_ICON: LazyLock<Vec<u8>> = LazyLock::new(|| gifts(&[((615, 200), 20)]));
    static MILESTONE: LazyLock<Vec<u8>> = LazyLock::new(|| gifts(&[((520, 628), 20)]));
    const VALUE: Snapshot = Snapshot::text(&[("万象收藏值", 100, 35)]);
    const DESK: Snapshot = Snapshot::text(&[("万象收藏", 100, 35)]);
    const PLANTS: Snapshot = Snapshot::text(&[("植物", 145, 42), ("收集度", 142, 654)]);
    let replay = Replay::new(
        &[
            (
                Snapshot::text(&[("万象收藏值", 100, 35), ("领取", 930, 535)]),
                Click((930, 535)),
            ),
            (REWARD, Click((640, 675))),
            (VALUE, Wait),
            (VALUE, Wait),
            (VALUE, Key(27)),
            (Snapshot(DESK.0, Some(&DESK_ICON)), Click((584, 238))),
            (Snapshot(PLANTS.0, Some(&MILESTONE)), Click((506, 658))),
            (REWARD, Click((640, 675))),
            (PLANTS, Key(27)),
            (DESK, Key(27)),
        ],
        HUD,
    );
    super::encyclopedia::claim(&replay).unwrap();
    replay.complete();
}

#[test]
fn encyclopedia_refuses_unrelated_confirmations_after_transition() {
    const UNRELATED: Snapshot = Snapshot::text(&[("购买", 640, 340), ("确认", 1020, 640)]);
    let mut steps = vec![(
        Snapshot::text(&[("万象收藏值", 100, 35), ("领取", 930, 535)]),
        Click((930, 535)),
    )];
    steps.extend([(UNRELATED, Wait); 27]);
    let replay = Replay::new(&steps, HUD);
    assert!(super::encyclopedia::claim(&replay).is_err());
    replay.complete();
}

fn beacon_at(x: usize, y: usize) -> Vec<u8> {
    let icon = image::load_from_memory(include_bytes!(
        "../../../../../../../resource/image/nav/beacon_bullseye.png"
    ))
    .unwrap()
    .into_rgb8();
    let mut pixels = vec![50; 1280 * 720 * 3];
    for (dx, dy, p) in icon.enumerate_pixels() {
        let i = ((y - 13 + dy as usize) * 1280 + x - 13 + dx as usize) * 3;
        let [r, g, b] = p.0;
        pixels[i..i + 3].copy_from_slice(&[b, g, r]);
    }
    pixels
}

#[test]
fn navigation_beacon_ignores_uniform_cyan_sky() {
    static CYAN: LazyLock<Vec<u8>> = LazyLock::new(|| [233, 235, 106].repeat(1280 * 720));
    static BEACON: LazyLock<Vec<u8>> = LazyLock::new(|| beacon_at(840, 210));
    assert_eq!(super::markers::beacon(&Snapshot(&[], Some(&CYAN))), None);
    assert_eq!(
        super::markers::beacon(&Snapshot(&[], Some(&BEACON))),
        Some((840, 210))
    );
}

const BAZAAR: Snapshot = Snapshot::text(&[("街市导览", 1135, 45)]);
const GUIDE: Snapshot = Snapshot::text(&[("街市导览", 88, 45), ("每日交游", 228, 170)]);
const NPC: Snapshot = Snapshot::text(&[
    ("exploration/interact_f.png", 860, 422),
    ("艾莎莎尼", 950, 420),
]);
#[test]
fn follow_map_beacon_then_claim_bazaar_rewards() {
    static RIGHT: LazyLock<Vec<u8>> = LazyLock::new(|| beacon_at(840, 240));
    static CENTER: LazyLock<Vec<u8>> = LazyLock::new(|| beacon_at(640, 240));
    const MAP: Snapshot =
        Snapshot::text(&[("友邻", 110, 545), ("nav/npc_aisashani.png", 315, 628)]);
    const CARD: Snapshot = Snapshot::text(&[
        ("友邻", 110, 545),
        ("艾莎莎尼", 1095, 450),
        ("寻找友邻", 1135, 527),
    ]);
    const CHOICES: Snapshot =
        Snapshot::text(&[("艾莎莎尼", 400, 505), ("去星空街市，逛街！", 992, 327)]);
    const CLAIM: Snapshot = Snapshot::text(&[
        ("街市导览", 90, 42),
        ("每日交游", 230, 166),
        ("去完成", 350, 523),
        ("领取", 880, 560),
    ]);
    let replay = Replay::new(
        &[
            (HUD, Command::Action("map")),
            (MAP, Click((110, 545))),
            (MAP, Click((315, 628))),
            (CARD, Click((1135, 527))),
            (MAP, Command::Action("map")),
            (Snapshot(HUD.0, Some(&RIGHT)), Command::Turn(96, 0)),
            (Snapshot(HUD.0, Some(&CENTER)), Command::Hold(b'W', 400)),
            (NPC, Command::Action("interact")),
            (CHOICES, Click((992, 327))),
            (BAZAAR, Key(116)),
            (CLAIM, Click((880, 560))),
            (REWARD, Click((640, 675))),
            (GUIDE, Key(27)),
        ],
        BAZAAR,
    );
    super::bazaar::claim(&replay).unwrap();
    replay.complete();
}

#[test]
fn arrival_is_not_assumed_after_an_unrelated_dialogue() {
    const OTHER: Snapshot = Snapshot::text(&[("艾莎莎尼", 400, 505), ("购买街市礼盒", 992, 327)]);
    let replay = Replay::new(&[(NPC, Command::Action("interact"))], OTHER);
    assert!(super::bazaar::claim(&replay).is_err());
    replay.complete();
}

#[test]
fn wrong_portrait_does_not_start_tracking() {
    const MAP: Snapshot =
        Snapshot::text(&[("友邻", 110, 545), ("nav/npc_aisashani.png", 315, 628)]);
    const WRONG: Snapshot = Snapshot::text(&[
        ("友邻", 110, 545),
        ("其他友邻", 1095, 450),
        ("寻找友邻", 1135, 527),
    ]);
    let replay = Replay::new(
        &[
            (MAP, Click((110, 545))),
            (MAP, Click((315, 628))),
            (WRONG, Command::Swipe((880, 628), (180, 628))),
            (WRONG, Command::Action("map")),
        ],
        HUD,
    );
    assert!(super::bazaar::claim(&replay).is_err());
    replay.complete();
}

#[cfg(windows)]
#[test]
fn require_the_footprint_label_under_the_gift_and_a_positive_close_target() {
    use super::{check_footprints, FootprintVisit};
    static GIFT: LazyLock<Vec<u8>> = LazyLock::new(|| gifts(&[((1000, 6), 20)]));
    let other = Snapshot(&[("活动中心足迹", 990, 55)], Some(&GIFT));
    let reward = Snapshot(&[("络米足迹", 990, 55)], Some(&GIFT));
    let book = Snapshot::text(&[("足迹手册", 95, 40)]);
    let unknown = Snapshot::text(&[]);
    let replay = Replay::new(
        &[
            (reward, Key(b'L')),
            (book, Key(27)),
            (book, Wait),
            (unknown, Wait),
            (book, Wait),
            (book, Click((1222, 40))),
        ],
        HUD,
    );
    for missing in [HUD, other] {
        assert_eq!(
            check_footprints(&replay, &missing, false),
            Ok(FootprintVisit::NoBadge)
        );
    }
    assert!(matches!(
        check_footprints(&replay, &reward, false),
        Ok(FootprintVisit::Returned(_))
    ));
    replay.complete();
}

#[cfg(windows)]
#[test]
fn missing_book_never_sends_escape_or_confirms_an_unknown_screen() {
    let blank = Snapshot::text(&[]);
    let mut steps = vec![(HUD, Key(b'L'))];
    steps.extend([(blank, Wait); 17]);
    let replay = Replay::new(&steps, blank);
    assert!(super::check_footprints(&replay, &HUD, true).is_err());
    replay.complete();
}
