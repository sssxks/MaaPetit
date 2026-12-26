use super::{
    super::{
        replay::{Replay, Snapshot},
        Command::*,
        Ui,
    },
    workflow::{leave, navigate, outcome, submit},
    RedeemOutcome,
};
use std::sync::LazyLock;

const HUD: Snapshot = Snapshot::text(&[("背包", 1200, 40)]);
const PHONE: Snapshot = Snapshot::text(&[("ui/phone_settings.png", 320, 610)]);
const SETTINGS: Snapshot =
    Snapshot::text(&[("设置", 112, 52), ("ui/settings_account.png", 600, 48)]);
const ACCOUNT: Snapshot = Snapshot::text(&[("前往兑换", 1084, 220)]);
const MODAL: Snapshot = Snapshot::text(&[("请输入兑换码", 640, 213), ("兑换", 639, 449)]);
const COOLDOWN: Snapshot = Snapshot::text(&[("请输入兑换码", 640, 213), ("兑换(4s)", 639, 449)]);
const SUCCESS: Snapshot = Snapshot::text(&[
    ("兑换提示", 640, 213),
    ("兑换成功", 600, 320),
    ("确认", 639, 458),
]);
const ERROR: Snapshot = Snapshot(
    &[
        ("请输入兑换码", 640, 213),
        ("兑换", 639, 449),
        ("已兑换", 620, 270),
    ],
    Some(&RED),
);
static RED: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut pixels = vec![0; 1280 * 720 * 3];
    for x in 450..750 {
        pixels[(270 * 1280 + x) * 3 + 2] = 255;
    }
    pixels
});

#[test]
fn open_from_hud_wait_for_cooldown_confirm_and_close() {
    let ui = Replay::new(
        &[
            (HUD, Action("phone")),
            (PHONE, Wait),
            (PHONE, Click((320, 610))),
            (SETTINGS, Click((600, 48))),
            (ACCOUNT, Click((1084, 220))),
            (MODAL, Click((580, 322))),
            (MODAL, Character(b'A')),
            (MODAL, Character(b'1')),
            (MODAL, Wait),
            (COOLDOWN, Wait),
            (MODAL, Click((639, 449))),
            (SUCCESS, Click((639, 458))),
            (ACCOUNT, Key(27)),
        ],
        HUD,
    );
    navigate(&ui).unwrap();
    submit(&ui, "A1", |_, expected| expected == "A1").unwrap();
    let (result, confirm) = outcome(&ui).unwrap();
    assert_eq!(result, RedeemOutcome::Redeemed);
    ui.click(confirm.unwrap(), 650).unwrap();
    leave(&ui).unwrap();
    ui.complete();
}

#[test]
fn wait_for_previous_inline_error_to_clear() {
    let ui = Replay::new(
        &[
            (ERROR, Click((737, 319))),
            (MODAL, Click((580, 322))),
            (MODAL, Character(b'B')),
            (MODAL, Wait),
            (ERROR, Wait),
            (MODAL, Click((639, 449))),
            (ERROR, Click((859, 212))),
            (ACCOUNT, Key(27)),
        ],
        HUD,
    );
    submit(&ui, "B", |_, _| true).unwrap();
    assert_eq!(outcome(&ui).unwrap(), (RedeemOutcome::Redeemed, None));
    leave(&ui).unwrap();
    ui.complete();
}

#[test]
fn lost_focus_or_mismatched_input_never_submits() {
    let steps = [
        (ACCOUNT, Click((1084, 220))),
        (MODAL, Click((580, 322))),
        (MODAL, Character(b'B')),
        (MODAL, Wait),
    ];
    let lost = Replay::new(&steps[..2], HUD);
    assert!(submit(&lost, "B", |_, _| panic!("unexpected verification")).is_err());
    lost.complete();
    let mismatch = Replay::new(&steps, MODAL);
    assert!(submit(&mismatch, "B", |_, _| false).is_err());
    mismatch.complete();
}

#[test]
fn ambiguous_results_do_not_confirm() {
    for frame in [
        Snapshot::text(&[
            ("兑换提示", 640, 213),
            ("网络异常", 640, 300),
            ("确认", 639, 458),
        ]),
        Snapshot::text(&[
            ("兑换提示", 640, 213),
            ("兑换成功", 640, 300),
            ("取消", 639, 458),
        ]),
    ] {
        assert!(outcome(&Replay::new(&[], frame)).is_err());
    }
}
