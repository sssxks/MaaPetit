mod catch;
mod dialogue;
mod fertilizer;
pub(super) mod fishing;
mod food;
mod jump;
mod pickup;
pub(super) mod regions;
mod sprint;
mod workshop;

use maa_framework::{context::Context, custom::ActionArgs};
use serde::Deserialize;
use std::time::{Duration, Instant};

use super::{color_template as template, input, journal::Journal, key, message};
pub(super) use dialogue::{Detector as DialogueDetector, LandingDialogue, State as DialogueState};
pub(super) use food::{clear as clear_hud, exhaustion, incoming_call};
pub(super) use sprint::{glow, running};

pub(super) fn left_pressed() -> bool {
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
    let record = enabled(context, "MaaPetit_Assist_HarvestStats");
    input::run(context, |session| {
        match Journal::scope(session, "assist", record, |journal| {
            monitor(session, record.then_some(journal)).map(|()| "辅助结束")
        }) {
            Ok(_) => true,
            Err(error) => {
                if !session.stopping() {
                    message::notify(context, args.node_name, error);
                }
                false
            }
        }
    })
}

fn monitor(
    session: &input::Session<'_>,
    mut journal: Option<&mut Journal>,
) -> Result<(), &'static str> {
    let context = session.context;
    let talk = enabled(context, "MaaPetit_Assist_Dialogue");
    let eat = enabled(context, "MaaPetit_Assist_AutoEat");
    let fishing = enabled(context, "MaaPetit_Assist_Fishing");
    let sprint = enabled(context, "MaaPetit_Assist_AutoSprint");
    let jump = enabled(context, "MaaPetit_Assist_AutoJump");
    let shore = enabled(context, "MaaPetit_Assist_AutoCatch");
    let bug = enabled(context, "MaaPetit_Assist_AutoBug");
    let pickup = enabled(context, "MaaPetit_Assist_Pickup");
    let remind = enabled(context, "MaaPetit_Assist_FertilizerReminder");
    let crafting = enabled(context, "MaaPetit_Assist_Crafting");
    let cooking = enabled(context, "MaaPetit_Assist_Cooking");
    let footprints = enabled(context, "MaaPetit_Assist_Footprints");
    let encyclopedia = enabled(context, "MaaPetit_Assist_Encyclopedia");
    if ![
        talk,
        fishing,
        eat,
        sprint,
        jump,
        shore,
        bug,
        pickup,
        footprints,
        encyclopedia,
        cooking,
        crafting,
        remind,
        journal.is_some(),
    ]
    .contains(&true)
    {
        return Err("未开启支持的辅助功能。");
    }
    let mut fertilizer = fertilizer::Fertilizer::new(remind);
    let mut food = food::Food::new(context, eat)?;
    let mut dialogue = dialogue::Dialogue::new(context, talk)?;
    let mut bench = (cooking || crafting)
        .then(|| workshop::Workshop::new(cooking, crafting).ok_or("无法读取制作过场图标。"))
        .transpose()?;
    let mut rewards = super::claim::Resident::new(footprints, encyclopedia);
    let prompts = (shore || bug)
        .then(|| catch::Prompts::load(shore, bug).ok_or("无法读取赶海或捕虫提示图标。"))
        .transpose()?;
    let pickup = pickup
        .then(|| pickup::Pickup::new(context).ok_or("拾取图标或过滤设置未能加载。"))
        .transpose()?;
    let tackle = if fishing {
        #[derive(Deserialize)]
        struct Display {
            profile: String,
        }
        let fullscreen = key::settings::<Display>(context, "MaaPetit_DisplayProfile")
            .is_some_and(|d| d.profile == "Fullscreen16x10");
        Some((
            fullscreen,
            fishing::Tackle::load(super::viewport::REFERENCE)
                .ok_or("无法读取鱼竿和工具栏模板。")?,
            fishing::BiteDetector::load(1.).ok_or("无法读取鱼钩模板。")?,
        ))
    } else {
        None
    };
    let jump_key = jump
        .then(|| key::resolve(context, "jump").ok_or("跳跃键配置无效。"))
        .transpose()?;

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
            fertilizer.reset();
            if let Some(bench) = &mut bench {
                bench.reset();
            }
            if !session.wait(Duration::from_millis(300)) {
                break;
            }
            continue;
        };
        let capture_started = Instant::now();
        let frame = session.capture().ok_or("常驻辅助截图失败。")?;
        if (frame.width(), frame.height()) != (1280, 720) {
            return Err("常驻辅助需要 1280×720 的识别画面。");
        }
        // Read a catch dialogue before an enabled advance can dismiss it.
        if let Some(log) = journal.as_deref_mut() {
            log.observe(&frame)?;
        }
        // After an input, discard this frame before dispatching another assist.
        let occupied =
            fertilizer.tick(session, &frame, capture_started)? || dialogue.tick(session, &frame)?;
        if occupied {
            if let Some(bench) = &mut bench {
                bench.reset();
            }
        }
        if occupied
            || food.tick(session, &frame)?
            || bench
                .as_mut()
                .map(|b| b.tick(session, &frame))
                .transpose()?
                .unwrap_or(false)
            || rewards.tick(session, &frame)?
        {
            latch.observe(None);
            walk = Walk::default();
            if !session.wait(Duration::from_millis(80)) {
                break;
            }
            continue;
        }
        if let Some((fullscreen, tools, detector)) = &tackle {
            if tools.hooked(frame.bgr(), detector, *fullscreen) {
                fishing::reel(session, &window, tools, journal.as_deref_mut())?;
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
                        return Err("捕捉时鼠标输入失败。");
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
                if detector.tick(session, &frame)? {
                    walk = Walk::default();
                    pickup_at = Instant::now() + Duration::from_millis(240);
                    continue;
                }
            }
        }
        if let Some(key) = jump_key {
            if now >= jump_at && latch.observe(Some(jump::prompt(frame.bgr()))) {
                if !session.press(key, Duration::ZERO) {
                    return Err("跳跃键输入失败。");
                }
                latch.pressed();
                jump_at = now + Duration::from_millis(550);
                walk = Walk::default();
                continue;
            }
        }
        if sprint && now >= sprint_at {
            sprint_at = now + Duration::from_millis(200);
            if walk.ready(now, sprint::moving() && sprint::walking(frame.bgr())) && sprint::moving()
            {
                if !session.press(key::Binding::Key(160), Duration::ZERO) {
                    return Err("冲刺键输入失败。");
                }
                sprint_at = now + Duration::from_millis(1800);
            }
        }
        if !session.wait(Duration::from_millis(80)) {
            break;
        }
    }
    Ok(())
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
