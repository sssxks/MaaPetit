use super::{
    state::{Signature, Watcher},
    *,
};
use crate::creature::Kind;

#[test]
fn signature_threshold_keeps_the_last_ocr_baseline_and_host_rounding() {
    let mask = |n| Signature::pack([10, 10], (0..100).map(move |i| i < n));
    let mut watcher = Watcher::default();
    let mut slots = [Slot::default(); 2];
    assert!(watcher.read_toast(slots, Some(mask(11))));
    assert!(watcher.read_toast(slots, Some(mask(11))));
    assert!(watcher.read_toast(slots, Some(mask(95))));
    // 9.5 rounds to 10 in the resident watcher and to 9 on desktop.
    assert!(!mask(95).same(&mask(85)));
    assert!(!watcher.read_toast(slots, Some(mask(85))));
    // Compare to 95, not to the skipped 85.
    assert!(watcher.read_toast(slots, Some(mask(84))));
    slots[1].friend = true;
    assert!(watcher.read_toast(slots, Some(mask(84))));
    assert!(watcher.read_toast(slots, None));
    assert!(watcher.read_toast(slots, Some(mask(84))));
}

#[test]
fn resident_stack_counts_suppressed_fish_and_prefers_radiant_copies() {
    let mut watcher = Watcher::default();
    let fish = Observation {
        species: Creature {
            name: "草鱼",
            kind: Kind::Fish,
            rarity: Rarity::Normal,
        },
        radiant: false,
        is_new: false,
    };
    let radiant = Observation {
        radiant: true,
        ..fish
    };
    let rows = |items: Vec<Observation<'static>>| Rows {
        bottom_index: items.len().checked_sub(1),
        observations: items,
        bottom_raw: "草鱼".into(),
    };
    watcher.suppress(None, 0.);
    assert!(watcher.accept(rows(vec![fish]), 4.5).is_empty());
    assert!(watcher.accept(rows(vec![fish]), 4.51).is_empty());
    assert_eq!(watcher.accept(rows(vec![radiant, fish]), 4.52), [radiant]);
    watcher.visible_toast(false, 5.);
    watcher.visible_toast(false, 5.36);
    assert_eq!(
        watcher.accept(rows(vec![fish, radiant]), 5.4),
        [radiant, radiant]
    );
}
