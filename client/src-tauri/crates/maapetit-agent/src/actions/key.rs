use std::time::Duration;

use maa_framework::{context::Context, custom::ActionArgs};
use serde::Deserialize;

use super::{input, message};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Button {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Binding {
    Key(u8),
    Mouse(Button),
}

fn physical(key: &str) -> Option<Binding> {
    let key = key.trim().to_ascii_uppercase();
    let code = match key.as_str() {
        "MOUSELEFT" | "左键" => return Some(Binding::Mouse(Button::Left)),
        "MOUSERIGHT" | "右键" => return Some(Binding::Mouse(Button::Right)),
        "MOUSEMIDDLE" | "中键" => return Some(Binding::Mouse(Button::Middle)),
        "MOUSEX1" | "THUMB1" | "侧键1" => return Some(Binding::Mouse(Button::X1)),
        "MOUSEX2" | "THUMB2" | "侧键2" => return Some(Binding::Mouse(Button::X2)),
        "ESC" | "ESCAPE" => 27,
        "SPACE" => 32,
        "ENTER" | "RETURN" => 13,
        "BACKSPACE" => 8,
        "TAB" => 9,
        "SHIFT" => 16,
        "CTRL" | "CONTROL" => 17,
        "ALT" => 18,
        "CAPSLOCK" => 20,
        "UP" => 38,
        "DOWN" => 40,
        "LEFT" => 37,
        "RIGHT" => 39,
        "INSERT" => 45,
        "DELETE" => 46,
        "HOME" => 36,
        "END" => 35,
        "PAGEUP" => 33,
        "PAGEDOWN" => 34,
        "LSHIFT" => 160,
        "RSHIFT" => 161,
        "LCTRL" => 162,
        "RCTRL" => 163,
        "LALT" => 164,
        "RALT" => 165,
        "WIN" | "META" | "LWIN" => 91,
        "RWIN" => 92,
        "APPS" => 93,
        "PAUSE" => 19,
        "PRINTSCREEN" => 44,
        "NUMLOCK" => 144,
        "SCROLLLOCK" => 145,
        "BACKQUOTE" => 192,
        "MINUS" => 189,
        "EQUAL" => 187,
        "BRACKETLEFT" => 219,
        "BRACKETRIGHT" => 221,
        "BACKSLASH" => 220,
        "SEMICOLON" => 186,
        "QUOTE" => 222,
        "COMMA" => 188,
        "PERIOD" => 190,
        "SLASH" => 191,
        "NUMPADADD" => 107,
        "NUMPADSUBTRACT" => 109,
        "NUMPADMULTIPLY" => 106,
        "NUMPADDIVIDE" => 111,
        "NUMPADDECIMAL" => 110,
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => key.as_bytes()[0],
        _ => {
            if let Some(digit) = key.strip_prefix("NUMPAD").filter(|n| n.len() == 1) {
                96 + digit.parse::<u8>().ok()?
            } else {
                let digits = key.strip_prefix('F')?;
                let n = digits.parse::<u8>().ok()?;
                if !(1..=24).contains(&n)
                    || !digits.as_bytes()[0].is_ascii_digit()
                    || digits.starts_with('0')
                {
                    return None;
                }
                111 + n
            }
        }
    };
    Some(Binding::Key(code))
}

fn default_key(action: &str) -> Option<&'static str> {
    Some(match action {
        "phone" | "menu" => "Esc",
        "tool_ring" => "Tab",
        "backpack" => "E",
        "footprints" => "L",
        "construction" => "K",
        "star_bay" => "X",
        "camera" => "C",
        "map" => "M",
        "memo" => "J",
        "emote" | "action_wheel" => "Q",
        "chat" => "Enter",
        "life_guide" => "G",
        "events" => "F2",
        "gacha" => "F3",
        "interact" | "skip" => "F",
        "jump" => "Space",
        "food" => "Z",
        "cursor" => "Alt",
        "stow_tool" => "R",
        "slow_walk" => "LCtrl",
        "toggle_run" => "LShift",
        "sprint" | "secondary_action" => "MouseRight",
        "forward" => "W",
        "left" => "A",
        "backward" => "S",
        "right" => "D",
        "primary_action" => "MouseLeft",
        _ => return None,
    })
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Seconds {
    Text(String),
    Number(f64),
}

impl Seconds {
    fn duration(&self) -> Option<Duration> {
        let value = match self {
            Self::Text(text) => text.trim().parse().ok()?,
            Self::Number(number) => *number,
        };
        Duration::try_from_secs_f64(value).ok()
    }
}

#[derive(Deserialize)]
struct Params {
    name: Option<String>,
    action: Option<String>,
    key: Option<String>,
    value: Option<String>,
    seconds: Option<Seconds>,
    post_delay: Option<Seconds>,
}

impl Params {
    fn raw(&self) -> Option<&str> {
        self.key
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(self.value.as_deref())
    }

    fn binding(&self, configured: impl FnOnce(&str) -> Option<String>) -> Option<Binding> {
        let target = self
            .name
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(self.action.as_deref().filter(|s| !s.is_empty()))
            .or_else(|| self.raw())?;
        match default_key(target) {
            Some(key) => physical(configured(target).as_deref().unwrap_or(key)),
            None => physical(target),
        }
    }

    fn timing(&self) -> Option<(Duration, Duration)> {
        if let Some(seconds) = &self.seconds {
            let duration = seconds.duration()?;
            if duration > Duration::from_secs(30) {
                return None;
            }
            return Some((duration, Duration::ZERO));
        }
        Some((
            Duration::ZERO,
            match &self.post_delay {
                Some(delay) => delay.duration()?,
                None => Duration::ZERO,
            },
        ))
    }
}

pub(super) fn resolve(context: &Context, action: &str) -> Option<Binding> {
    physical(
        configured(context, action)
            .as_deref()
            .unwrap_or(default_key(action)?),
    )
}

fn configured(context: &Context, action: &str) -> Option<String> {
    let node = match action {
        "phone" => "MaaPetit_Key_Phone",
        "map" => "MaaPetit_Key_Map",
        "backpack" => "MaaPetit_Key_Backpack",
        "menu" => "MaaPetit_Key_Menu",
        "interact" => "MaaPetit_Key_Interact",
        "jump" => "MaaPetit_Key_Jump",
        "skip" => "MaaPetit_Key_Skip",
        _ => return None,
    };
    settings::<Params>(context, node)?.raw().map(str::to_owned)
}

#[cfg(windows)]
pub(super) fn sprint_binding(context: &Context) -> Option<Binding> {
    match settings::<Params>(context, "MaaPetit_Key_Sprint") {
        Some(params) => physical(params.raw()?),
        None => resolve(context, "sprint"),
    }
}

/// Resolve a movement override from its pipeline node without changing other
/// actions that explicitly request the default physical key.
#[cfg(windows)]
pub(super) fn movement_binding(context: &Context, key: u8) -> Option<Binding> {
    let node = match key {
        b'W' => "MaaPetit_Key_Forward",
        b'S' => "MaaPetit_Key_Backward",
        b'A' => "MaaPetit_Key_Left",
        b'D' => "MaaPetit_Key_Right",
        _ => return None,
    };
    match settings::<Params>(context, node) {
        Some(params) => physical(params.raw()?),
        None => Some(Binding::Key(key)),
    }
}

pub(super) fn settings<T: serde::de::DeserializeOwned>(context: &Context, node: &str) -> Option<T> {
    #[derive(Deserialize)]
    struct Node<T> {
        action: Action<T>,
    }
    #[derive(Deserialize)]
    struct Action<T> {
        param: Custom<T>,
    }
    #[derive(Deserialize)]
    struct Custom<T> {
        custom_action_param: T,
    }
    let data = context.get_node_data(node).ok()??;
    let node: Node<T> = serde_json::from_str(&data).ok()?;
    Some(node.action.param.custom_action_param)
}
pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    let parsed = serde_json::from_str::<Params>(args.param)
        .ok()
        .and_then(|params| {
            let binding = params.binding(|action| configured(context, action))?;
            let (duration, delay) = params.timing()?;
            Some((binding, duration, delay))
        });
    let Some((binding, duration, delay)) = parsed else {
        message::notify(
            context,
            args.node_name,
            "游戏按键未执行：按键或时间参数无效。",
        );
        return false;
    };
    input::run(context, |session| {
        session.press(binding, duration) && (delay.is_zero() || session.wait(delay))
    })
}

pub(super) fn click(context: &Context, args: &ActionArgs<'_>) -> bool {
    let rect = args.box_rect;
    let Some(x) = rect.x.checked_add(rect.width / 2) else {
        return false;
    };
    let Some(y) = rect.y.checked_add(rect.height / 2) else {
        return false;
    };
    input::run(context, |session| session.click(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_logical_actions_before_physical_keys() {
        let params: Params = serde_json::from_str(r#"{"action":"left","key":"left"}"#).unwrap();
        assert_eq!(params.binding(|_| None), Some(Binding::Key(b'A')));
        assert_eq!(physical("Left"), Some(Binding::Key(37)));
        let params: Params = serde_json::from_str(r#"{"name":"phone","key":"Esc"}"#).unwrap();
        assert_eq!(
            params.binding(|_| Some("MouseX1".into())),
            Some(Binding::Mouse(Button::X1))
        );
        assert_eq!(params.binding(|_| Some("invalid".into())), None);
    }

    #[test]
    fn validates_extended_key_ranges() {
        assert_eq!(physical("F24"), Some(Binding::Key(135)));
        assert_eq!(physical("Numpad9"), Some(Binding::Key(105)));
        for raw in ["F01", "F25", "F+2", "Numpad10", "Ctrl+K", ""] {
            assert_eq!(physical(raw), None);
        }
    }
}
