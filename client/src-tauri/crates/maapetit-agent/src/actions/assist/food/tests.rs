use super::*;
use std::path::PathBuf;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource/image")
}

fn paste(bgr: &mut [u8], name: &str, x: usize, y: usize) {
    let icon = image::open(root().join(name)).unwrap().into_rgb8();
    for (dx, dy, p) in icon.enumerate_pixels() {
        let offset = ((y + dy as usize) * 1280 + x + dx as usize) * 3;
        let [r, g, b] = p.0;
        bgr[offset..offset + 3].copy_from_slice(&[b, g, r]);
    }
}

fn view() -> Vec<u8> {
    let mut bgr = [74, 90, 80].repeat(1280 * 720);
    paste(&mut bgr, "exploration/food_z_key.png", 1080, 592);
    let mask = image::open(root().join("exploration/food_zero_mask.png"))
        .unwrap()
        .into_luma8();
    for (dx, dy, p) in mask.enumerate_pixels() {
        let offset = ((562 + dy as usize) * 1280 + 1023 + dx as usize) * 3;
        if p[0] > 127 {
            bgr[offset..offset + 3].copy_from_slice(&[45, 125, 240]);
        }
    }
    bgr
}

#[test]
fn zero_mask_rejects_an_eight_a_trailing_zero_and_an_open_curve() {
    let bgr = view();
    let read = |image: &[u8]| gauge::digit(image.as_chunks::<3>().0, (1091, 601));
    assert_eq!(read(&bgr), Some(0));
    for (x, y, w, h, color) in [
        (1025, 569, 12, 2, [45, 125, 240]),
        (1018, 561, 3, 16, [45, 125, 240]),
        (1025, 567, 12, 4, [74, 90, 80]),
    ] {
        let mut f = bgr.clone();
        for j in y..y + h {
            for i in x..x + w {
                let pos = (j * 1280 + i) * 3;
                f[pos..pos + 3].copy_from_slice(&color);
            }
        }
        assert_ne!(read(&f), Some(0));
    }
}

#[test]
fn requires_visible_food_tab_and_tool_idle() {
    let rod = image::open(root().join("fishing/rod_action_icon.png"))
        .unwrap()
        .into_luma8();
    let hud = Hud::load(&root(), Rod::reference(&rod)).unwrap();
    let mut bgr = view();
    for y in 558..588 {
        for x in 1075..1107 {
            let pos = (y * 1280 + x) * 3;
            let color = if x < 1090 {
                [20, 175, 220]
            } else {
                [0, 35, 100]
            };
            bgr[pos..pos + 3].copy_from_slice(&color);
        }
    }
    assert_eq!(hud.inspect(&bgr), None, "menu without Tab");
    paste(&mut bgr, "fishing/tool_tab.png", 1190, 584);
    assert_eq!(hud.inspect(&bgr), Some(0));
    let mut call = bgr.clone();
    for (left, color) in [(1125, [0, 0, 245]), (1183, [0, 245, 125])] {
        for y in 140..170 {
            for x in left..left + 30 {
                let pos = (y * 1280 + x) * 3;
                call[pos..pos + 3].copy_from_slice(&color);
            }
        }
    }
    assert_eq!(hud.inspect(&call), None, "incoming call");
    let mut empty = bgr.clone();
    paste(&mut empty, "exploration/food_empty.png", 1075, 557);
    assert_eq!(hud.inspect(&empty), None, "empty quick slot");
    paste(&mut bgr, "fishing/rod_action_icon.png", 1194, 625);
    assert_eq!(hud.inspect(&bgr), None, "active rod");
}

#[test]
fn missing_hud_does_not_rearm_or_trigger_a_repeated_press() {
    let mut cycle = Cycle::default();
    let now = Instant::now();
    assert!(!cycle.observe(Some(0)));
    assert!(cycle.observe(Some(0)));
    cycle.pressed = Some(now);
    assert!(cycle.blocked(now + Duration::from_secs(2)));
    assert!(!cycle.blocked(now + Duration::from_secs(3)));
    for digit in [
        None,
        None,
        Some(0),
        Some(0),
        Some(3),
        None,
        Some(0),
        Some(0),
        Some(3),
        Some(4),
        Some(0),
    ] {
        assert!(!cycle.observe(digit));
    }
    assert!(cycle.observe(Some(0)));
}

#[test]
fn tool_presses_and_dialogue_gaps_break_continuity() {
    let start = Instant::now();
    let mut cycle = Cycle::default();
    let mut fired = Vec::new();
    for i in (0..=42).filter(|i| !(21..=24).contains(i)) {
        if cycle.due(start + Duration::from_millis(i * 100), i != 10) && cycle.observe(Some(0)) {
            fired.push(i);
        }
    }
    assert_eq!(fired, [41]);
}
