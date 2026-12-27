use super::cast::{Device, Frame, Vision, run};
use anyhow::{Result, bail, ensure};
use image::{
    Rgba, RgbaImage,
    imageops::{FilterType, resize},
};
use imageproc::drawing::{draw_hollow_circle_mut, draw_line_segment_mut};
use petit_hud::{self as hud, Center, ROD_BUTTON, ReticleCandidate, ReticleState};
use petit_task::{
    BiteAction, BiteWait, Cast, CastAction as Action, CastObservation, RELEASE_MS, Reel as PcReel,
};
use std::{collections::VecDeque, sync::Arc, time::Duration};
use tokio::time::{Instant, advance};

#[derive(Clone, Copy)]
enum Scene {
    Idle,
    Ready,
    Bite,
    Reel,
    Red,
}

use Scene::*;

fn frame(scene: Scene) -> Frame {
    let mut pixels = RgbaImage::new(1280, 576);
    let white = Rgba([255; 4]);
    match scene {
        Idle => {}
        Ready => {
            for dx in -2..=2 {
                let dx = dx as f32;
                draw_line_segment_mut(&mut pixels, (1120. + dx, 452.), (1128. + dx, 428.), white);
                draw_line_segment_mut(&mut pixels, (1128. + dx, 428.), (1152. + dx, 412.), white);
            }
            for r in 25..=29 {
                draw_hollow_circle_mut(&mut pixels, (1162, 286), r, white);
            }
        }
        Bite => {
            let icon = image::load_from_memory(include_bytes!(
                "../../../../../resource/image/fishing/bite_icon.png"
            ))
            .unwrap()
            .to_rgba8();
            for (x, y, &Rgba([r, g, b, a])) in
                resize(&icon, 20, 20, FilterType::Triangle).enumerate_pixels()
            {
                pixels.put_pixel(100 + x, 100 + y, Rgba([b, g, r, a]));
            }
        }
        Reel | Red => {
            for r in 16..=24 {
                draw_hollow_circle_mut(&mut pixels, (1138, 419), r, white);
            }
            if matches!(scene, Red) {
                for y in 199..=201 {
                    draw_line_segment_mut(
                        &mut pixels,
                        (300., y as f32),
                        (500., y as f32),
                        Rgba([45, 45, 255, 255]),
                    );
                }
                for y in 285..375 {
                    for x in 0..240 {
                        pixels.put_pixel(x, y, Rgba([121, 122, 123, 255]));
                    }
                }
            }
        }
    }
    Arc::new(pixels.into_raw())
}

struct Game {
    frames: VecDeque<(u64, Scene)>,
    checks: usize,
    events: Vec<(Instant, String, [i32; 2])>,
    cost: u64,
    lose_focus: Option<usize>,
    fail: Option<usize>,
}

impl Game {
    fn new(scenes: &[Scene]) -> Self {
        Self {
            frames: scenes.iter().map(|&s| (100, s)).collect(),
            checks: 0,
            events: vec![],
            cost: 0,
            lose_focus: None,
            fail: None,
        }
    }

    fn actions(&self) -> Vec<&str> {
        self.events.iter().map(|e| e.1.as_str()).collect()
    }
}

impl Device for Game {
    async fn read(&mut self) -> Result<Frame> {
        let Some((ms, scene)) = self.frames.pop_front() else {
            bail!("EOF")
        };
        advance(Duration::from_millis(ms)).await;
        Ok(frame(scene))
    }
    async fn check(&mut self) -> Result<()> {
        self.checks += 1;
        ensure!(self.lose_focus != Some(self.checks), "focus lost");
        Ok(())
    }
    async fn send(&mut self, action: &str, point: [i32; 2]) -> Result<()> {
        self.events.push((Instant::now(), action.to_owned(), point));
        advance(Duration::from_millis(self.cost)).await;
        ensure!(self.fail != Some(self.events.len()), "send failed");
        Ok(())
    }
}

#[derive(Default)]
struct Sight {
    empty: bool,
    missing_ring: bool,
    miss_once: bool,
}

impl Vision for Sight {
    fn prepare(&mut self, _frame: &[u8]) -> Result<()> {
        Ok(())
    }
    fn shadows(&mut self) -> Result<Vec<Center>> {
        Ok(if self.empty {
            vec![]
        } else {
            vec![[600., 300.]]
        })
    }
    fn ring(&mut self) -> Result<Option<ReticleCandidate>> {
        if self.missing_ring {
            return Ok(None);
        }
        let (cx, cy, state) = if std::mem::take(&mut self.miss_once) {
            (500, 200, ReticleState::Miss)
        } else {
            (600, 300, ReticleState::Hit)
        };
        Ok(Some(ReticleCandidate {
            cx,
            cy,
            state,
            score: 1.,
        }))
    }
}

#[tokio::test(start_paused = true)]
async fn all_preflight_failures_leave_the_screen_untouched() {
    for (probe, empty, first, second, left) in [
        (true, false, Ready, Ready, 1),
        (false, true, Ready, Ready, 1),
        (false, false, Idle, Ready, 1),
        (false, false, Ready, Idle, 0),
    ] {
        let mut game = Game::new(&[first, second]);
        let mut sight = Sight {
            empty,
            ..Sight::default()
        };
        assert_eq!(
            run(&mut game, &mut sight, !probe, None).await.unwrap(),
            None
        );
        assert_eq!(game.frames.len(), left);
        assert!(game.events.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn lost_focus_prevents_move_but_never_blocks_up() {
    let mut game = Game::new(&[Ready, Ready, Idle]);
    game.lose_focus = Some(2);
    let mut sight = Sight {
        miss_once: true,
        ..Sight::default()
    };
    assert_eq!(
        run(&mut game, &mut sight, true, None)
            .await
            .unwrap_err()
            .to_string(),
        "focus lost"
    );
    assert_eq!(game.actions(), ["DOWN", "UP"]);
    assert_eq!(game.events[1].2, ROD_BUTTON);
}

#[tokio::test(start_paused = true)]
async fn broken_stream_and_unacknowledged_down_still_release_at_the_last_point() {
    for hooked in [false, true] {
        for timeout in [false, true] {
            let mut game = Game::new(&[Ready, Ready]);
            if hooked {
                game.frames.extend([(100, Idle), (100, Bite)]);
            }
            if timeout {
                game.fail = Some(if hooked { 3 } else { 1 });
            }
            let err = run(&mut game, &mut Sight::default(), true, None)
                .await
                .unwrap_err();
            assert_eq!(err.to_string(), if timeout { "send failed" } else { "EOF" });
            assert_eq!(
                game.actions(),
                ["DOWN", "UP"].repeat(if hooked { 2 } else { 1 })
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn idle_or_timeout_never_presses_on_a_stale_bite() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("result.png");
    for late in [false, true] {
        let mut game = Game::new(&[Ready, Ready]);
        if late {
            game.frames.extend([(7000, Idle), (24000, Bite)]);
        } else {
            game.frames.extend([
                (100, Idle),
                (1900, Ready),
                (100, Ready),
                (100, Ready),
                (100, Bite),
            ]);
        }
        let mut sight = Sight {
            missing_ring: late,
            ..Sight::default()
        };
        let result = run(&mut game, &mut sight, true, Some(&file)).await.unwrap();
        assert_eq!(
            result,
            Some(if late {
                Action::NoBite
            } else {
                Action::Cancelled
            })
        );
        assert_eq!(game.actions(), ["DOWN", "UP"]);
        assert!(!file.exists());
    }
}

#[tokio::test(start_paused = true)]
async fn touch_times_start_at_completion_and_only_toast_bands_are_saved() {
    for (red, rest, samples) in [(60, 160, 14), (100, 100, 15)] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("result.png");
        let mut game = Game::new(&[
            Ready, Ready, Idle, Idle, Idle, Bite, Red, Red, Reel, Idle, Idle,
        ]);
        game.frames[6].0 = red;
        game.frames.extend([(100, Idle); 10]);
        game.cost = 300;
        let mut sight = Sight {
            miss_once: true,
            ..Sight::default()
        };
        assert_eq!(
            run(&mut game, &mut sight, true, Some(&file)).await.unwrap(),
            Some(Action::Finished)
        );
        assert_eq!(game.events[1].2, [2194, 851]);
        assert_eq!(
            game.actions(),
            ["DOWN", "MOVE", "UP", "DOWN", "UP", "DOWN", "UP"]
        );
        assert_eq!(
            (game.events[4].0 - game.events[3].0).as_millis(),
            300 + rest
        );
        assert_eq!(game.checks, 14);
        let sheet = image::open(&file).unwrap().into_rgb8();
        assert_eq!(sheet.dimensions(), (240, 90 * samples));
        assert!(
            sheet
                .pixels()
                .take(240 * 90)
                .all(|p| p.0 == [123, 122, 121])
        );
        let saved = std::fs::read(&file).unwrap();
        let mut again = Game::new(&[Ready, Ready]);
        assert!(
            run(&mut again, &mut sight, true, Some(&file))
                .await
                .is_err()
        );
        assert_eq!(again.frames.len(), 2);
        assert_eq!(std::fs::read(&file).unwrap(), saved);
    }
}

#[test]
fn desktop_and_touch_follow_the_same_hook_and_red_pulses() {
    fn view(scene: Scene) -> CastObservation {
        super::cast::observe(&frame(scene)).unwrap()
    }
    assert!(hud::observe_fishing(&vec![0; 1280 * 576 * 3]).is_none());
    let mut touch = Cast::default();
    let mut desktop = BiteWait::new(24.);
    assert_eq!(
        touch.step(
            0,
            CastObservation {
                fish: true,
                ..view(Ready)
            },
            false,
            0
        ),
        Action::Aim
    );
    assert_eq!(
        touch.step(
            1200,
            CastObservation {
                hit: true,
                ..view(Ready)
            },
            true,
            1200
        ),
        Action::Release
    );
    assert_eq!(desktop.step(2., false, true), BiteAction::Wait);
    assert_eq!(touch.step(3200, view(Ready), false, 2000), Action::Wait);
    let hook = view(Bite);
    assert_eq!(desktop.step(2.1, hook.bite, false), BiteAction::Hook);
    assert_eq!(touch.step(3300, hook, false, 2100), Action::Hold);
    let mut reel = PcReel::default();
    for (elapsed, held, scene, expected) in [
        (1300, 1300, Reel, Action::Hold),
        (1400, 1400, Red, Action::Rest),
        (1545, 100, Red, Action::Hold),
        (1605, 160, Red, Action::Rest),
        (1840, 190, Reel, Action::Hold),
    ] {
        let obs = view(scene);
        let red = obs.red;
        let hold = reel.should_hold(
            Duration::from_millis(elapsed),
            red,
            true,
            Duration::from_millis(held),
        );
        assert_eq!(hold, expected == Action::Hold);
        let now = 3300 + elapsed;
        let mobile = touch.step(now, obs, true, held);
        assert_eq!(mobile, expected);
        if mobile == Action::Rest {
            for (delay, action) in [(RELEASE_MS - 1, Action::Rest), (RELEASE_MS, Action::Hold)] {
                let resumed = reel.should_hold(
                    Duration::from_millis(elapsed + delay),
                    red,
                    false,
                    Duration::from_millis(delay),
                );
                assert_eq!(resumed, action == Action::Hold);
                assert_eq!(touch.step(now + delay, view(scene), false, delay), action);
            }
        }
    }
    assert_eq!(reel.tension().events(), 1);
    assert!(!reel.observe_idle(true));
    assert!(reel.should_hold(
        Duration::from_secs(2),
        false,
        true,
        Duration::from_millis(350)
    ));
    assert_eq!(touch.step(5300, view(Ready), true, 350), Action::Hold);
    assert!(reel.observe_idle(true));
    assert_eq!(touch.step(5400, view(Ready), true, 450), Action::Finished);
}
