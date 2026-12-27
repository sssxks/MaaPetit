//! Equip from the PC tool wheel. No menu dismissal or blind slot selection.
use super::super::{
    assist::{clear_hud, fishing::Tackle},
    input::{HeldKeys, Session},
    key::{self, Binding},
    template::{hsv, Binary},
    viewport::Display,
    vision::Frame,
};
use super::Result;
use image::{
    imageops::{resize, FilterType},
    GrayImage,
};
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_TAB};

const HUD: &str = "请返回游戏主界面，松开按键后重试。";
const MANUAL: &str = "无法确认工具盘中的鱼竿，请手动装备后重试。";
const TAB: u8 = VK_TAB.0 as u8;

fn hands_free(holding_tab: bool) -> Result {
    // SAFETY: read only the current key state, including mouse buttons.
    let busy = (1..=254)
        .any(|vk| !(holding_tab && vk == i32::from(TAB)) && unsafe { GetAsyncKeyState(vk) < 0 });
    if busy {
        Err(HUD)
    } else {
        Ok(())
    }
}

pub(super) fn ensure(session: &Session<'_>, tools: &Tackle, display: &Display) -> Result {
    let capture = || {
        session.foreground().ok_or(HUD)?;
        display.capture(session).ok_or(HUD)
    };
    let ready = |frame: &Frame<'_>| tools.ready(frame.bgr());
    let frame = capture()?;
    hands_free(false)?;
    if ready(&frame) {
        return Ok(());
    }
    // Never release a user's cast, guess a remapped key, or close a modal.
    if !tools.tab(frame.bgr())
        || tools.shifted(frame.bgr())
        || key::resolve(session.context, "tool_ring") != Some(Binding::Key(TAB))
        || !clear_hud(&frame.masked_uid().ok_or(HUD)?)
    {
        return Err(HUD);
    }
    let image = image::open("resource/image/fishing/wheel_rod_icon.png")
        .map_err(|_| MANUAL)?
        .into_luma8();
    let wheel = Wheel::new(&image, display.view.horizontal());
    // OCR may outlive a HUD transition. Revalidate the tool key immediately
    // before taking ownership of it, and skip the wheel if the rod is ready.
    let before = capture()?;
    hands_free(false)?;
    if !tools.tab(before.bgr()) || tools.shifted(before.bgr()) {
        return Err(HUD);
    }
    if tools.equipped(before.bgr()) {
        return Ok(());
    }

    hands_free(false)?;
    let mut held = HeldKeys::begin(session, &[Binding::Key(TAB)])?;
    held.wait(session, Duration::from_millis(350))?;
    let frame = capture()?;
    let (x, y) = wheel.slot(frame.bgr()).ok_or(MANUAL)?;
    hands_free(true)?;
    let dy = ((y - 360) as f64 / display.view.vertical()).round_ties_even() as i32;
    if !session.turn(x - 640, dy) {
        return Err(HUD);
    }
    held.wait(session, Duration::from_millis(180))?;
    let selected = capture()?;
    if !wheel.selected(selected.bgr(), (x, y)) {
        return Err(MANUAL);
    }
    hands_free(true)?;
    held.release()?;

    for millis in [350, 250] {
        if !session.wait(Duration::from_millis(millis)) {
            return Err(HUD);
        }
        let after = capture()?;
        hands_free(false)?;
        if ready(&after) {
            return Ok(());
        }
    }
    Err(MANUAL)
}

struct Wheel {
    masks: Vec<Binary>,
    horizontal: f64,
}

impl Wheel {
    fn new(image: &GrayImage, horizontal: f64) -> Self {
        let masks = [1., 0.95, 1.05, 0.90, 0.85].map(|scale| {
            let width = (f64::from(image.width()) * scale * horizontal).round_ties_even() as u32;
            let height = (f64::from(image.height()) * scale).round_ties_even() as u32;
            let icon = resize(image, width, height, FilterType::Triangle);
            Binary::new(width as usize, height as usize, |x, y| {
                icon[(x as u32, y as u32)][0] >= 128
            })
        });
        Self {
            masks: masks.into(),
            horizontal,
        }
    }

    fn slot(&self, bgr: &[u8]) -> Option<(i32, i32)> {
        const SIZE: usize = 460;
        let pixels = bgr.as_chunks::<3>().0;
        let value = |x: usize, y: usize| {
            let [b, g, r] = pixels[(y + 130) * 1280 + x + 410];
            b.max(g).max(r)
        };
        // Row sums give constant-time horizontal runs in the 15×15 ellipse
        // around a dark pixel. Suppress dark scenery far from the bright wheel.
        let mut bright = vec![[0u16; SIZE + 1]; SIZE];
        for (y, row) in bright.iter_mut().enumerate() {
            for x in 0..SIZE {
                row[x + 1] = row[x] + u16::from(value(x, y) >= 170);
            }
        }
        let mut count = 0;
        let mask = Binary::new(SIZE, SIZE, |x, y| {
            let near = value(x, y) < 135
                && (y.saturating_sub(7)..=(y + 7).min(SIZE - 1)).any(|row| {
                    let dx = [7, 7, 7, 6, 6, 5, 4, 0][row.abs_diff(y)];
                    bright[row][(x + dx + 1).min(SIZE)] > bright[row][x.saturating_sub(dx)]
                });
            count += usize::from(near);
            near
        });
        if count < 120 {
            return None;
        }
        self.masks.iter().find_map(|glyph| {
            let (x, y) = mask.find(glyph, 0.62, |x, y| {
                let dx = (x.abs_diff(230) as f64 / self.horizontal).round_ties_even() as usize;
                let radius = dx.pow(2) + y.abs_diff(230).pow(2);
                (125 * 125..=205 * 205).contains(&radius)
            })?;
            Some((x as i32 + 410, y as i32 + 130))
        })
    }

    fn selected(&self, bgr: &[u8], (x, y): (i32, i32)) -> bool {
        let pixels = bgr.as_chunks::<3>().0;
        let gold = (y - 48..y + 48)
            .flat_map(|row| (x - 48..x + 48).map(move |col| (row * 1280 + col) as usize))
            .filter(|&i| {
                let [b, g, r] = pixels[i];
                let [h, s, v] = hsv(r.into(), g.into(), b.into());
                (14..=36).contains(&h) && s >= 95 && v >= 185
            })
            .take(900)
            .count();
        gold >= 900
            && self
                .slot(bgr)
                .is_some_and(|(cx, cy)| cx.abs_diff(x) <= 12 && cy.abs_diff(y) <= 12)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn slot_image(icon: &GrayImage, center: (usize, usize), background: [u8; 3]) -> Vec<u8> {
        let mut image = [60, 80, 90].repeat(1280 * 720);
        let (cx, cy) = center;
        for y in cy - 34..=cy + 34 {
            for x in cx - 34..=cx + 34 {
                if cx.abs_diff(x).pow(2) + cy.abs_diff(y).pow(2) <= 34 * 34 {
                    let offset = (y * 1280 + x) * 3;
                    image[offset..offset + 3].copy_from_slice(&background);
                }
            }
        }
        for (x, y, p) in icon.enumerate_pixels() {
            if p[0] >= 128 {
                let x = cx + x as usize - icon.width() as usize / 2;
                let y = cy + y as usize - icon.height() as usize / 2;
                let offset = (y * 1280 + x) * 3;
                image[offset..offset + 3].copy_from_slice(&[30, 40, 50]);
            }
        }
        image
    }

    fn template(name: &str) -> GrayImage {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource/image");
        image::open(root.join(name)).unwrap().into_luma8()
    }

    #[test]
    fn confirmed_on_scaled_rod_slots_only_when_highlighted() {
        let rod = template("fishing/wheel_rod_icon.png");
        let wheel = Wheel::new(&rod, 1.);
        for (scale, (x, y)) in [(0.90, (642, 191)), (1.05, (642, 182)), (1., (579, 528))] {
            let icon = resize(
                &rod,
                (rod.width() as f64 * scale).round() as u32,
                (rod.height() as f64 * scale).round() as u32,
                FilterType::CatmullRom,
            );
            let plain = slot_image(&icon, (x, y), [220, 232, 240]);
            let slot = wheel.slot(&plain).unwrap();
            assert!(slot.0.abs_diff(x as i32) <= 3 && slot.1.abs_diff(y as i32) <= 3);
            assert!(!wheel.selected(&plain, slot));
            let selected = slot_image(&icon, (x, y), [50, 210, 247]);
            assert!(wheel.selected(&selected, slot));
            assert!(!wheel.selected(&selected, (760, 480)));
        }
    }

    #[test]
    fn a_squeezed_side_slot_uses_the_unsqueezed_wheel_radius() {
        let rod = template("fishing/wheel_rod_icon.png");
        let wheel = Wheel::new(&rod, 0.75);
        let icon = resize(
            &rod,
            (rod.width() as f64 * 0.75).round_ties_even() as u32,
            rod.height(),
            FilterType::Triangle,
        );
        let selected = slot_image(&icon, (756, 360), [50, 210, 247]);
        let slot = wheel.slot(&selected).unwrap();
        assert!(slot.0.abs_diff(756) <= 3 && slot.1.abs_diff(360) <= 3);
        assert!(wheel.selected(&selected, slot));
    }

    #[test]
    fn rejects_unrelated_tool_icons_and_icons_outside_ring() {
        let rod = template("fishing/wheel_rod_icon.png");
        let wheel = Wheel::new(&rod, 1.);
        let highlighted = [50, 210, 247];
        for name in [
            "exploration/wheel_tongs_icon.png",
            "exploration/wheel_axe_icon.png",
        ] {
            assert!(wheel
                .slot(&slot_image(&template(name), (784, 444), highlighted))
                .is_none());
        }
        assert!(wheel
            .slot(&slot_image(&rod, (640, 360), highlighted))
            .is_none());
        assert!(wheel.slot(&vec![0; 1280 * 720 * 3]).is_none());
    }
}
