mod catch;
mod dialogue;
mod fishing;
mod jump;
mod pickup;
mod regions;
mod sprint;

use maa_framework::{context::Context, custom::ActionArgs};
use serde::Deserialize;
use std::time::{Duration, Instant};

use super::{color_template as template, input, key, message};

fn left_pressed() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    // SAFETY: Read the state of a valid mouse virtual key.
    unsafe { GetAsyncKeyState(VK_LBUTTON.0.into()) < 0 }
}

#[derive(Deserialize)]
struct Switch {
    value: bool,
}

fn enabled(context: &Context, name: &str) -> bool {
    super::key::settings::<Switch>(context, name).is_some_and(|s| s.value)
}

#[derive(Default)]
struct Walk {
    consecutive: u8,
    last: Option<Instant>,
}

impl Walk {
    fn ready(&mut self, now: Instant, walking: bool) -> bool {
        if !walking
            || self
                .last
                .is_none_or(|last| now.duration_since(last) > Duration::from_millis(400))
        {
            self.consecutive = 0;
        }
        self.last = Some(now);
        if walking {
            self.consecutive += 1;
        }
        if self.consecutive >= 3 {
            self.consecutive = 0;
            true
        } else {
            false
        }
    }
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    let talk = enabled(context, "MaaPetit_Assist_Dialogue");
    let fishing = enabled(context, "MaaPetit_Assist_Fishing");
    let sprint = enabled(context, "MaaPetit_Assist_AutoSprint");
    let jump = enabled(context, "MaaPetit_Assist_AutoJump");
    let shore = enabled(context, "MaaPetit_Assist_AutoCatch");
    let bug = enabled(context, "MaaPetit_Assist_AutoBug");
    let prompts = if shore || bug {
        let Some(prompts) = catch::Prompts::load(shore, bug) else {
            message::notify(context, args.node_name, "无法读取赶海或捕虫提示图标。");
            return false;
        };
        Some(prompts)
    } else {
        None
    };
    let pickup = if enabled(context, "MaaPetit_Assist_Pickup") {
        let Some(detector) = pickup::Pickup::new(context) else {
            message::notify(context, args.node_name, "拾取图标或过滤设置未能加载。");
            return false;
        };
        Some(detector)
    } else {
        None
    };
    if !talk && !fishing && !sprint && !jump && pickup.is_none() && prompts.is_none() {
        message::write(args.node_name, "未开启支持的辅助功能。");
        return false;
    }
    let rod = if fishing {
        let Some(rod) = fishing::Rod::load() else {
            message::notify(context, args.node_name, "无法读取鱼竿模板。");
            return false;
        };
        Some(rod)
    } else {
        None
    };
    let jump_key = if jump {
        let Some(binding) = key::resolve(context, "jump") else {
            message::notify(context, args.node_name, "跳跃键配置无效。");
            return false;
        };
        Some(binding)
    } else {
        None
    };
    let mut dialogue = match dialogue::Dialogue::new(context, talk) {
        Ok(detector) => detector,
        Err(error) => {
            message::notify(context, args.node_name, error);
            return false;
        }
    };
    input::run(context, |session| {
        let mut latch = jump::Latch::default();
        let mut walk = Walk::default();
        let mut sprint_at = Instant::now();
        let mut jump_at = sprint_at;
        let mut pickup_at = sprint_at;
        let mut catch_at = sprint_at;
        while !session.stopping() {
            let Some((_, window)) = session.foreground() else {
                walk = Walk::default();
                latch.observe(None);
                dialogue.reset();
                if !session.wait(Duration::from_millis(300)) {
                    break;
                }
                continue;
            };
            let Some(frame) = session.capture() else {
                return false;
            };
            if (frame.width(), frame.height()) != (1280, 720) {
                message::notify(
                    context,
                    args.node_name,
                    "常驻辅助需要 1280×720 的识别画面。",
                );
                return false;
            }
            match dialogue.tick(session, &frame) {
                Ok(true) => {
                    latch.observe(None);
                    walk = Walk::default();
                    if !session.wait(Duration::from_millis(80)) {
                        break;
                    }
                    continue;
                }
                Err(error) => {
                    if !session.stopping() {
                        message::notify(context, args.node_name, error);
                    }
                    return false;
                }
                Ok(false) => {}
            }
            if let Some(rod) = &rod {
                if rod.hooked(&frame) {
                    if let Err(e) = fishing::reel(session, &window, rod) {
                        message::notify(context, args.node_name, e);
                        return false;
                    }
                    walk = Walk::default();
                    latch.observe(None);
                    if !session.wait(Duration::from_millis(700)) {
                        break;
                    }
                    continue;
                }
            }
            let now = Instant::now();
            if let Some(prompts) = &prompts {
                if now >= catch_at && !left_pressed() {
                    catch_at = now + Duration::from_millis(100);
                    if prompts.visible(frame.bgr()) && window.active() && !left_pressed() {
                        if !session.press(
                            key::Binding::Mouse(key::Button::Left),
                            Duration::from_millis(50),
                        ) {
                            return false;
                        }
                        catch_at = Instant::now() + Duration::from_millis(750);
                        walk = Walk::default();
                        latch.observe(None);
                        continue;
                    }
                }
            }
            if let Some(detector) = &pickup {
                if now >= pickup_at {
                    pickup_at = now + Duration::from_millis(200);
                    match detector.tick(session, &frame) {
                        Ok(true) => {
                            walk = Walk::default();
                            pickup_at = Instant::now() + Duration::from_millis(240);
                            continue;
                        }
                        Ok(false) => {}
                        Err(error) => {
                            if !session.stopping() {
                                message::notify(context, args.node_name, error);
                            }
                            return false;
                        }
                    }
                }
            }
            if let Some(key) = jump_key {
                if now >= jump_at && latch.observe(Some(jump::prompt(frame.bgr()))) {
                    if !session.press(key, Duration::ZERO) {
                        return false;
                    }
                    latch.pressed();
                    jump_at = now + Duration::from_millis(550);
                    walk = Walk::default();
                    continue;
                }
            }
            if sprint && now >= sprint_at {
                sprint_at = now + Duration::from_millis(200);
                if walk.ready(now, sprint::moving() && sprint::walking(frame.bgr()))
                    && sprint::moving()
                {
                    if !session.press(key::Binding::Key(160), Duration::ZERO) {
                        return false;
                    }
                    sprint_at = now + Duration::from_millis(1800);
                }
            }
            if !session.wait(Duration::from_millis(80)) {
                break;
            }
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sprint_requires_three_fresh_walking_observations() {
        let mut walk = Walk::default();
        let start = Instant::now();
        for (ms, moving) in [
            (0, true),
            (200, true),
            (400, false),
            (600, true),
            (800, true),
            (1600, true),
            (1800, true),
        ] {
            assert!(!walk.ready(start + Duration::from_millis(ms), moving));
        }
        assert!(walk.ready(start + Duration::from_millis(2000), true));
    }
}
