//! Foreground auto-eat only. Never open the inventory or answer a food prompt.
mod gauge;
mod hud;
#[cfg(test)]
mod tests;
use super::super::{vision::Frame, zh};
use super::{
    catch::Prompts,
    fishing::Rod,
    input::Session,
    key::{self, Binding},
};
pub(in crate::actions) use hud::incoming_call;
use hud::Hud;
use maa_framework::context::Context;
use std::{
    path::Path,
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_MENU, VK_RBUTTON, VK_SHIFT, VK_TAB, VK_Z,
};

const SCAN: Duration = Duration::from_millis(800);
const GUARD: Duration = Duration::from_millis(2400);
const COOLDOWN: Duration = Duration::from_millis(4200);

#[derive(Default)]
struct Cycle {
    last: Option<Instant>,
    scan: Option<Instant>,
    pressed: Option<Instant>,
    previous: Option<u8>,
}

impl Cycle {
    fn due(&mut self, now: Instant, idle: bool) -> bool {
        // Dialogue and foreground loss bypass the assist dispatcher. A gap
        // must never contribute the first observation of a later attempt.
        if !idle
            || self
                .last
                .is_none_or(|last| now - last > Duration::from_millis(350))
        {
            self.previous = None;
            self.scan = Some(now + SCAN);
        }
        self.last = Some(now);
        if !idle
            || self.scan.is_some_and(|at| at > now)
            || self.pressed.is_some_and(|at| now - at < COOLDOWN)
        {
            return false;
        }
        self.scan = Some(now + SCAN);
        true
    }

    fn observe(&mut self, digit: Option<u8>) -> bool {
        let previous = std::mem::replace(&mut self.previous, digit);
        if self.pressed.is_some() {
            if digit.is_some_and(|n| n != 0) && previous.is_some_and(|n| n != 0) {
                self.pressed = None;
            }
            return false;
        }
        previous == Some(0) && digit == Some(0)
    }

    fn blocked(&self, now: Instant) -> bool {
        self.pressed.is_some_and(|at| now - at < GUARD)
    }
}

fn hands_free() -> bool {
    [
        VK_LBUTTON, VK_RBUTTON, VK_TAB, VK_MENU, VK_CONTROL, VK_SHIFT, VK_Z,
    ]
    .into_iter()
    .all(|vk| {
        // SAFETY: GetAsyncKeyState only reads the supplied virtual key.
        unsafe { GetAsyncKeyState(vk.0.into()) >= 0 }
    })
}

pub(in crate::actions) fn clear(frame: &Frame<'_>) -> bool {
    let Some(labels) = frame.ocr([930, 0, 350, 112]) else {
        return false;
    };
    if !labels.iter().any(|hit| {
        hit.score >= 0.8
            && matches!(
                zh::normalize(hit.text.trim()).as_str(),
                "背包"
                    | "络米足迹"
                    | "星湾"
                    | "街市导览"
                    | "バッグ"
                    | "ルミートレイル"
                    | "Backpack"
            )
    }) {
        return false;
    }
    // Refuse menus, choice dialogs and tool messages. This read runs only
    // after two independent zero detections, never on ordinary movement.
    frame.ocr([200, 120, 1000, 540]).is_some_and(|hits| {
        hits.iter().all(|hit| {
            let text = zh::normalize(&hit.text);
            ![
                "取消", "确认", "确定", "返回", "关闭", "来电", "接听", "食用", "力气", "菜单",
                "地图", "购买", "传送", "选择", "领取", "跳过", "继续", "配方", "制作", "烹饪",
                "Cancel", "Confirm", "Skip",
            ]
            .iter()
            .any(|word| text.contains(word))
        })
    })
}

fn load() -> Result<(Hud, Prompts), &'static str> {
    let rod = Rod::load().ok_or("无法读取鱼竿模板。")?;
    let hud = Hud::load(Path::new("resource/image"), rod).ok_or("无法读取食物快捷栏模板。")?;
    let prompt = Prompts::load(true, true).ok_or("无法读取捕捉提示图标。")?;
    Ok((hud, prompt))
}

/// One observation only. The task owns confirmation, input and cooldown.
pub(in crate::actions) fn exhaustion() -> Result<impl FnMut(&Frame<'_>) -> bool, &'static str> {
    let (hud, prompt) = load()?;
    Ok(move |frame: &Frame<'_>| {
        (frame.width(), frame.height()) == (1280, 720)
            && hands_free()
            && hud.inspect(frame.bgr()) == Some(0)
            && !prompt.visible(frame.bgr())
            && clear(frame)
    })
}

struct Watcher {
    hud: Hud,
    prompt: Prompts,
    key: Binding,
    cycle: Cycle,
}
pub(super) struct Food(Option<Watcher>);

impl Food {
    pub(super) fn new(context: &Context, enabled: bool) -> Result<Self, &'static str> {
        if !enabled {
            return Ok(Self(None));
        }
        let (hud, prompt) = load()?;
        let key = key::resolve(context, "food")
            .filter(|v| *v == Binding::Key(b'Z'))
            .ok_or("自动吃食物需要 Z 快捷键。")?;
        Ok(Self(Some(Watcher {
            hud,
            prompt,
            key,
            cycle: Cycle::default(),
        })))
    }
    pub(super) fn tick(
        &mut self,
        session: &Session<'_>,
        frame: &Frame<'_>,
    ) -> Result<bool, &'static str> {
        let Some(w) = self.0.as_mut() else {
            return Ok(false);
        };
        let now = Instant::now();
        if !w.cycle.due(now, hands_free()) {
            return Ok(w.cycle.blocked(now));
        }
        let digit = w.hud.inspect(frame.bgr());
        if !w.cycle.observe(digit) {
            return Ok(false);
        }
        w.cycle.previous = None;
        if w.prompt.visible(frame.bgr()) || !clear(frame) {
            return Ok(false);
        }
        let Some(fresh) = session.capture() else {
            return Ok(false);
        };
        if (fresh.width(), fresh.height()) != (1280, 720)
            || w.hud.inspect(fresh.bgr()) != Some(0)
            || w.prompt.visible(fresh.bgr())
            || !hands_free()
            || session.foreground().is_none()
        {
            return Ok(false);
        }
        if !session.press(w.key, Duration::ZERO) {
            return Err("自动吃食物按键失败。");
        }
        w.cycle.pressed = Some(Instant::now());
        Ok(true)
    }
}
