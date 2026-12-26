use super::super::{
    replay::{Replay, Snapshot},
    Command::*,
};
use super::*;

const ALL: &str = r#"{"meteor_types":"all","max_open":0}"#;
const HUD: Snapshot = Snapshot::text(&[("背包", 1200, 40)]);
const BAG: Snapshot = Snapshot::text(&[
    ("消耗品", 910, 32),
    ("ui/meteor_flying.png", 930, 148),
    ("ui/meteor_drifting.png", 1070, 148),
]);
const DETAIL: Snapshot = Snapshot::text(&[
    ("消耗品", 910, 32),
    ("飛 流 星", 752, 230),
    ("打開", 750, 466),
]);
const CARD: Snapshot = Snapshot::text(&[("領取", 640, 570)]);
const TOP: Command = Swipe((1030, 220), (1030, 540));
const DOWN: Command = Swipe((1030, 540), (1030, 220));
const SELECT: Command = Click((930, 148));
const OPEN: Command = Click((750, 466));
const CLAIM: Command = Click((640, 570));
const CLOSE: Command = Click((1222, 30));

#[test]
fn type_filter_selects_only_drifting_and_stops_at_limit() {
    let replay = Replay::new(
        &[
            (Snapshot::text(&[("奇物商城", 230, 201)]), Key(ESC)),
            (HUD, Action("backpack")),
            (
                Snapshot::text(&[("默认顺序", 1010, 675)]),
                Click((1222, 216)),
            ),
            (BAG, TOP),
            (BAG, Click((1070, 148))),
            (
                Snapshot::text(&[
                    ("消耗品", 910, 32),
                    ("漂流星", 752, 230),
                    ("打开", 750, 466),
                ]),
                OPEN,
            ),
            (Snapshot::text(&[]), Wait),
            (CARD, CLAIM),
            (
                Snapshot::text(&[("点击屏幕继续", 640, 635), ("消耗品", 910, 32)]),
                Click((640, 675)),
            ),
            (BAG, CLOSE),
        ],
        HUD,
    );
    let mut count = Count::default();
    claim(
        &replay,
        r#"{"meteor_types":"drifting","max_open":1}"#,
        &mut count,
    )
    .unwrap();
    assert_eq!((count.flying, count.drifting), (0, 1));
    replay.complete();
}

#[test]
fn rescans_after_claiming_and_rechecks_the_bottom() {
    let empty = Snapshot::text(&[("消耗品", 910, 32)]);
    let replay = Replay::new(
        &[
            (BAG, TOP),
            (BAG, SELECT),
            (DETAIL, OPEN),
            (CARD, CLAIM),
            (empty, DOWN),
            (empty, DOWN),
            (empty, CLOSE),
        ],
        HUD,
    );
    let mut count = Count::default();
    claim(&replay, ALL, &mut count).unwrap();
    assert_eq!((count.flying, count.drifting), (1, 0));
    replay.complete();
}

#[test]
fn icon_alone_cannot_open_a_wrong_or_ambiguous_item() {
    for last in [
        Snapshot::text(&[
            ("消耗品", 910, 32),
            ("漂流星", 752, 230),
            ("打开", 750, 466),
        ]),
        Snapshot::text(&[
            ("消耗品", 910, 32),
            ("飞流星礼盒", 752, 230),
            ("打开", 750, 466),
        ]),
        Snapshot::text(&[
            ("消耗品", 910, 32),
            ("礼盒", 752, 230),
            ("飞流星", 752, 270),
            ("打开", 750, 466),
        ]),
        Snapshot::text(&[
            ("消耗品", 910, 32),
            ("飞流星", 752, 230),
            ("漂流星", 752, 270),
            ("打开", 750, 466),
        ]),
        Snapshot::text(&[
            ("消耗品", 910, 32),
            ("飞流星", 752, 230),
            ("全部打开", 750, 466),
        ]),
        Snapshot::text(&[
            ("消耗品", 910, 32),
            ("飞流星", 752, 230),
            ("打开", 750, 466),
            ("打开", 610, 466),
        ]),
        Snapshot::text(&[("飞流星", 752, 230), ("打开", 750, 466)]),
    ] {
        let replay = Replay::new(&[(BAG, TOP), (BAG, SELECT)], last);
        assert!(claim(&replay, ALL, &mut Count::default()).is_err());
        replay.complete();
    }
}

#[test]
fn full_bag_overrides_claim_button_and_never_confirms() {
    let blocked = Snapshot::text(&[
        ("背包已滿", 600, 245),
        ("確認", 640, 430),
        ("領取", 640, 570),
    ]);
    let replay = Replay::new(&[(BAG, TOP), (BAG, SELECT), (DETAIL, OPEN)], blocked);
    let mut count = Count::default();
    assert!(claim(&replay, ALL, &mut count)
        .unwrap_err()
        .contains("背包已满"));
    assert_eq!(count.flying, 0);
    replay.complete();
}

#[test]
fn delayed_or_stuck_postcard_never_repeats_an_open_or_claim() {
    for already_clicked in [false, true] {
        let mut steps = vec![(BAG, TOP), (BAG, SELECT), (DETAIL, OPEN)];
        if already_clicked {
            steps.push((CARD, CLAIM));
            steps.extend([(CARD, Wait); 13]);
        } else {
            steps.extend([(DETAIL, Wait); 20]);
        }
        let replay = Replay::new(&steps, BAG);
        let mut count = Count::default();
        assert!(claim(&replay, ALL, &mut count).is_err());
        assert_eq!(count.flying, 0);
        replay.complete();
    }
}

#[test]
fn malformed_limits_cannot_fall_back_to_opening_all() {
    for param in [
        r#"{"meteor_types":"all","max_open":-1}"#,
        r#"{"meteor_types":"all","max_open":true}"#,
        r#"{"meteor_types":"other","max_open":1}"#,
        r#"{"meteor_types":"all"}"#,
    ] {
        let replay = Replay::new(&[], BAG);
        assert!(claim(&replay, param, &mut Count::default()).is_err());
    }
    assert_eq!(Options::parse(ALL).unwrap().limit(), 500);
    assert_eq!(
        Options::parse(r#"{"meteor_types":"flying","max_open":501}"#)
            .unwrap()
            .limit(),
        500
    );
}
