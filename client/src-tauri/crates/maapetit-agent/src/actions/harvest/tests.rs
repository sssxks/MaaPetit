use super::*;
use maa_framework::common::Rect;

fn hit(text: &str, x: i32, y: i32) -> TextHit {
    TextHit {
        text: text.into(),
        score: 0.95,
        rect: Rect {
            x,
            y: y - 10,
            width: 70,
            height: 20,
        },
    }
}

fn gain(cy: usize, name: &str) -> TextHit {
    hit(name, 72, cy as i32)
}

fn canvas() -> Vec<u8> {
    vec![180; 1280 * 720 * 3]
}

pub(in crate::actions) fn toast(frame: &mut [u8], cy: usize, width: usize, friend: bool) {
    let px = frame.as_chunks_mut::<3>().0;
    for y in cy - 23..cy + 23 {
        px[y * 1280 + 66..y * 1280 + 260].fill([35; 3]);
        let start = if friend { cy - 17 } else { cy - 10 };
        let end = if friend { cy - 2 } else { cy + 10 };
        if (start..end).contains(&y) && y % 2 == 0 {
            px[y * 1280 + 72..y * 1280 + 72 + width].fill([248; 3]);
        }
        if friend && (cy + 7..cy + 17).contains(&y) && y % 2 == 0 {
            px[y * 1280 + 72..y * 1280 + 142].fill([168; 3]);
        }
        for x in 22usize..65 {
            let radius = (x.abs_diff(43).pow(2) + y.abs_diff(cy).pow(2)) as f64;
            px[y * 1280 + x] = match radius.sqrt() as u32 {
                0..=8 => [225; 3],
                9..=11 => [15; 3],
                12..=18 => [200, 120, 190],
                19..=20 => [255; 3],
                _ => [180; 3],
            };
        }
    }
}

fn bubble(frame: &mut [u8]) {
    let px = frame.as_chunks_mut::<3>().0;
    for y in 535..680 {
        px[y * 1280 + 360..y * 1280 + 920].fill([212, 234, 236]);
    }
    for y in 560..577 {
        px[y * 1280 + 400..y * 1280 + 712].fill([62; 3]);
    }
}

#[test]
fn two_casts_of_the_same_species_need_an_intervening_clear_frame() {
    let mut watcher = Watcher::default();
    let mut frame = canvas();
    toast(&mut frame, 411, 90, false);
    let start = Instant::now();
    let read = |_| Some(vec![gain(411, "草鱼"), hit("×1", 146, 411)]);
    assert_eq!(watcher.sample(&frame, true, start, read).len(), 1);
    watcher.between_casts(&frame);
    assert!(watcher
        .sample(&frame, true, start + Duration::from_secs(1), read)
        .is_empty());
    watcher.between_casts(&canvas());
    assert_eq!(
        watcher
            .sample(&frame, true, start + Duration::from_secs(4), read)
            .len(),
        1
    );
}

#[test]
fn named_grass_carp_is_upgraded_by_first_radiant_dialogue_only_once() {
    let mut watcher = Watcher::default();
    let mut frame = canvas();
    let start = Instant::now();
    toast(&mut frame, 411, 90, false);
    let events = watcher.sample(&frame, true, start, |roi| {
        assert_eq!(roi, screen::STACK);
        Some(vec![gain(411, "草魚"), hit("×1", 146, 411)])
    });
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, CatchKind::Fishing);
    assert_eq!(events[0].catch.name.as_deref(), Some("草鱼"));
    assert_eq!(events[0].catch.rarity, Rarity::Purple);
    assert!(!events[0].catch.is_gold);
    assert!(!events[0].upgrade);
    assert!(watcher
        .sample(
            &frame,
            true,
            start + Duration::from_millis(260),
            |_| panic!("stationary toast re-read")
        )
        .is_empty());

    bubble(&mut frame);
    let upgrades = watcher.sample(&frame, true, start + Duration::from_millis(750), |roi| {
        assert_eq!(roi, screen::DIALOGUE);
        Some(vec![hit("第一次钓到了草鱼的焕彩个体！", 410, 575)])
    });
    assert_eq!(upgrades.len(), 1);
    assert!(upgrades[0].upgrade && upgrades[0].catch.radiant && upgrades[0].catch.is_new);
    assert!(watcher
        .sample(&frame, true, start + Duration::from_secs(9), |_| panic!(
            "stationary dialogue re-read"
        ))
        .is_empty());
}

#[test]
fn rapid_duplicates_rolling_stack_and_clear_then_insect() {
    let mut watcher = Watcher::default();
    let start = Instant::now();
    let mut frame = canvas();
    let mut sample = |frame: &[u8], t, hits: Vec<TextHit>| {
        let mut hits = Some(hits);
        watcher.sample(frame, false, start + Duration::from_millis(t), |_| {
            hits.take()
        })
    };
    toast(&mut frame, 411, 95, false);
    assert_eq!(sample(&frame, 0, vec![gain(411, "草莓蟹 x1")]).len(), 1);
    toast(&mut frame, 355, 95, false);
    assert_eq!(
        sample(&frame, 300, vec![gain(355, "草莓蟹"), gain(411, "草莓蟹")]).len(),
        1
    );
    toast(&mut frame, 411, 40, false);
    assert!(sample(&frame, 600, vec![gain(355, "草莓蟹"), gain(411, "苹果")]).is_empty());
    toast(&mut frame, 355, 40, false);
    toast(&mut frame, 411, 95, false);
    assert_eq!(
        sample(&frame, 950, vec![gain(355, "苹果"), gain(411, "草莓蟹")]).len(),
        1
    );
    let blank = canvas();
    assert!(sample(&blank, 1250, vec![]).is_empty());
    assert!(sample(&blank, 1650, vec![]).is_empty());
    let mut bug = canvas();
    toast(&mut bug, 411, 132, false);
    let events = sample(&bug, 2200, vec![gain(411, "獨角仙")]);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, CatchKind::Insect);
}

#[test]
fn reject_friend_rows_and_split_dishes_even_when_the_name_is_a_creature() {
    for (friend, hits) in [
        (true, vec![gain(401, "草鱼")]),
        (
            false,
            vec![
                gain(401, "草鱼"),
                TextHit {
                    score: 0.43,
                    ..gain(421, "好友")
                },
            ],
        ),
        (false, vec![gain(411, "海胆"), hit("龙虾汤 x1", 144, 411)]),
    ] {
        let mut frame = canvas();
        toast(&mut frame, 411, 100, friend);
        let mut hits = Some(hits);
        let events = Watcher::default().sample(&frame, false, Instant::now(), |_| hits.take());
        assert!(hits.is_none());
        assert!(events.is_empty());
    }
}

#[test]
fn dialogue_fallback_retries_failed_ocr_but_throttles_identical_frames() {
    let mut frame = canvas();
    let start = Instant::now();
    let mut watcher = Watcher::default();
    bubble(&mut frame);
    assert!(watcher.sample(&frame, true, start, |_| None).is_empty());
    assert!(watcher
        .sample(&frame, true, start + Duration::from_millis(50), |_| panic!(
            "sampled too soon"
        ))
        .is_empty());
    let events = watcher.sample(&frame, true, start + Duration::from_millis(250), |_| {
        Some(vec![hit("第一次抓到了发光的萤火虫！", 400, 560)])
    });
    assert_eq!(events.len(), 1);
    assert!(!events[0].upgrade && events[0].catch.is_new);
    assert_eq!(events[0].kind, CatchKind::Insect);
}

#[test]
fn seasonal_name_survives_split_ocr_and_radiant_upgrade() {
    let mut watcher = Watcher::default();
    let mut frame = canvas();
    let start = Instant::now();
    toast(&mut frame, 411, 132, false);
    let events = watcher.sample(&frame, true, start, |_| {
        Some(vec![gain(411, "雲果的"), hit("草魚 ×1", 144, 411)])
    });
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].catch.name.as_deref(), Some("云果的草鱼"));
    assert_eq!(events[0].kind, CatchKind::Fishing);
    assert_eq!(events[0].catch.rarity, Rarity::Purple);
    bubble(&mut frame);
    let upgrades = watcher.sample(&frame, true, start + Duration::from_millis(750), |_| {
        Some(vec![hit("第一次钓到了云果的草鱼的焕彩个体！", 410, 575)])
    });
    assert_eq!(upgrades.len(), 1);
    assert_eq!(upgrades[0].catch.name, events[0].catch.name);
    assert!(upgrades[0].upgrade && upgrades[0].catch.radiant && upgrades[0].catch.is_new);
}

#[test]
fn failed_bottom_ocr_retries_without_dropping_the_previous_stack() {
    let mut watcher = Watcher::default();
    let start = Instant::now();
    let mut frame = canvas();
    toast(&mut frame, 411, 90, false);
    let first = watcher.sample(&frame, false, start, |_| Some(vec![gain(411, "草莓蟹")]));
    assert_eq!(first.len(), 1);
    toast(&mut frame, 355, 90, false);
    toast(&mut frame, 411, 125, false);
    let mut reads = 0;
    for (ms, response) in [
        (180, None),
        (360, Some(vec![])),
        (540, Some(vec![gain(355, "草莓蟹")])),
        (720, Some(vec![gain(355, "草莓蟹"), gain(411, "獨角仙")])),
    ] {
        let mut response = response;
        let events = watcher.sample(&frame, false, start + Duration::from_millis(ms), |_| {
            reads += 1;
            response.take()
        });
        if ms == 720 {
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].catch.name.as_deref(), Some("独角仙"));
        } else {
            assert!(events.is_empty());
        }
    }
    assert_eq!(reads, 4);
    assert!(watcher
        .sample(
            &frame,
            false,
            start + Duration::from_millis(900),
            |_| panic!("committed toast re-read")
        )
        .is_empty());
}
