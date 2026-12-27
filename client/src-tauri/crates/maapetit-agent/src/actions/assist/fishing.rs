mod bite;
mod tackle;
pub(super) use tackle::Rod;
pub(in crate::actions) use tackle::Tackle;

pub(in crate::actions) use bite::BiteDetector;
use std::time::{Duration, Instant};

use maapetit_account::FishingEvent;
use petit_hud::DesktopFishing;
use petit_task::Reel;

use super::super::{
    input::{GameWindow, HeldMouse, Session},
    journal::Journal,
    key::Button,
};

#[derive(Debug, PartialEq)]
enum Step {
    Hold,
    Rest,
    Finish,
    Timeout,
}

#[derive(Default)]
struct Lift {
    reel: Reel,
}

impl Lift {
    fn step(
        &mut self,
        elapsed: Duration,
        held: bool,
        since_input: Duration,
        idle: bool,
        red: bool,
    ) -> Step {
        if elapsed >= Duration::from_secs(45) {
            return Step::Timeout;
        }
        if self.reel.observe_idle(idle) {
            return Step::Finish;
        }
        let red = elapsed >= Duration::from_millis(1100) && red;
        if self.reel.should_hold(elapsed, red, held, since_input) {
            Step::Hold
        } else {
            Step::Rest
        }
    }
}

fn press(window: &GameWindow) -> Result<HeldMouse, &'static str> {
    if super::left_pressed() || !window.active() {
        return Err("左键已占用或游戏不在前台");
    }
    HeldMouse::down(Button::Left).ok_or("按下鼠标失败")
}

/// A running lift owns at most one button. Dropping it releases on all failure paths.
pub(super) fn reel(
    session: &Session<'_>,
    window: &GameWindow,
    tackle: &Tackle,
    mut journal: Option<&mut Journal>,
) -> Result<(), &'static str> {
    if session.stopping() {
        return Ok(());
    }
    let mut held = Some(press(window)?);
    let start = Instant::now();
    let mut changed = start;
    let mut lift = Lift::default();
    let mut cast = false;
    while !session.stopping() && window.active() {
        let frame = session.capture().ok_or("收线截图失败")?;
        let hud = DesktopFishing::new(frame.bgr()).ok_or("收线时画面尺寸变化")?;
        let elapsed = start.elapsed();
        let idle = elapsed >= Duration::from_millis(800) && tackle.resting(frame.bgr());
        let red = elapsed >= Duration::from_millis(1100) && !idle && hud.red_line();
        if session.stopping() || !window.active() {
            break;
        }
        let previous = lift.reel.tension().events();
        let step = lift.step(elapsed, held.is_some(), changed.elapsed(), idle, red);
        match step {
            Step::Hold if held.is_none() => {
                held = Some(press(window)?);
                changed = Instant::now();
            }
            Step::Rest | Step::Finish | Step::Timeout if held.is_some() => {
                if !held.take().unwrap().release() {
                    return Err("松开鼠标失败");
                }
                changed = Instant::now();
            }
            _ => {}
        }
        // The toast appears before the idle HUD returns. Release first when
        // requested, then inspect the capture without extending a red pull.
        if let Some(log) = journal.as_deref_mut() {
            if !cast {
                log.fishing(&frame, FishingEvent::Cast)?;
                cast = true;
            }
            if lift.reel.tension().events() > previous {
                log.fishing(&frame, FishingEvent::RedPause)?;
            }
            log.observe(&frame)?;
            if step == Step::Timeout {
                log.fishing(&frame, FishingEvent::Timeout)?;
            }
        }
        match step {
            Step::Finish => return Ok(()),
            Step::Timeout => return Err("收线超时，已松开左键"),
            _ => {}
        }
        if !session.wait(Duration::from_millis(12)) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::imageops::{resize, FilterType};
    use std::path::Path;

    #[test]
    fn hook_and_rod_are_independent_desktop_cues() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource/image/fishing");
        let icon = image::open(root.join("bite_icon.png")).unwrap().into_rgb8();
        let rod_image = image::open(root.join("rod_action_icon.png"))
            .unwrap()
            .into_luma8();
        let rod = Rod::reference(&rod_image);
        let mut frame = vec![0; 1280 * 720 * 3];
        for (x, y, p) in icon.enumerate_pixels() {
            let at = ((y + 550) * 1280 + x + 500) as usize * 3;
            frame[at..at + 3].copy_from_slice(&[p[2], p[1], p[0]]);
        }
        let mut icons = petit_hud::BiteIcons::default();
        let bgr = |img: image::RgbImage| {
            let mut pixels = img.into_raw();
            for pixel in pixels.as_chunks_mut::<3>().0 {
                pixel.swap(0, 2);
            }
            pixels
        };
        let small = bgr(resize(&icon, 10, 11, FilterType::Triangle));
        let width = icon.width() as usize;
        icons.add(&bgr(icon), width, &small, 10).unwrap();
        let patch: Vec<_> = frame
            .chunks_exact(1280 * 3)
            .skip(520)
            .take(90)
            .flat_map(|row| &row[450 * 3..570 * 3])
            .copied()
            .collect();
        let hit = icons.best(patch, 120).unwrap();
        assert_eq!(hit.bounds[..2], [50, 30]);
        assert!(!rod.shifted(&frame));
        for (x, y, p) in rod_image.enumerate_pixels() {
            let at = ((y + 620) * 1280 + x + 1190) as usize * 3;
            frame[at..at + 3].fill(p[0]);
        }
        assert!(rod.shifted(&frame));
        assert!(!rod.idle(&frame));
        for y in 480..580 {
            let at = (y * 1280 + 320 + y / 2) * 3;
            frame[at..at + 3].copy_from_slice(&[45, 45, 255]);
        }
        assert!(DesktopFishing::new(&frame).unwrap().red_line());
    }

    #[test]
    fn transient_idle_does_not_lift_or_start_a_new_press() {
        let mut lift = Lift::default();
        let mut step = |ms, held, idle| {
            let time = Duration::from_millis(ms);
            lift.step(time, held, time, idle, false)
        };
        assert_eq!(step(1300, true, false), Step::Hold);
        assert_eq!(step(1340, true, true), Step::Hold);
        assert_eq!(step(1380, true, false), Step::Hold);
        assert_eq!(step(5000, true, true), Step::Hold);
        assert_eq!(step(5040, true, true), Step::Finish);
        let mut released = Lift::default();
        let elapsed = Duration::from_millis(5050);
        assert_eq!(
            released.step(elapsed, false, Duration::from_millis(100), true, false),
            Step::Rest
        );
    }

    #[test]
    fn hookset_red_pulse_and_two_idle_frames() {
        use Duration as D;
        let mut lift = Lift::default();
        let mut step = |ms, held, age, idle, red| {
            lift.step(D::from_millis(ms), held, D::from_millis(age), idle, red)
        };
        assert_eq!(step(950, true, 950, false, true), Step::Hold);
        assert_eq!(step(1100, true, 1100, false, true), Step::Rest);
        assert_eq!(step(1144, false, 44, false, true), Step::Rest);
        assert_eq!(step(1145, false, 45, false, true), Step::Hold);
        assert_eq!(step(1305, true, 160, false, true), Step::Rest);
        assert_eq!(step(1350, false, 45, true, false), Step::Rest);
        assert_eq!(step(1400, false, 95, true, false), Step::Finish);
        assert_eq!(step(45000, true, 1000, false, false), Step::Timeout);
        assert_eq!(
            lift.reel.tension().events(),
            1,
            "red pulses belong to the same episode"
        );
    }
}
