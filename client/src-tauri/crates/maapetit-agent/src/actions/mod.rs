#[cfg(windows)]
mod close_game;
mod input;
mod key;
mod message;
mod movement;

use maa_framework::{context::Context, custom::ActionArgs};

type Action = fn(&Context, &ActionArgs<'_>) -> bool;

pub(super) const ACTIONS: &[(&str, Action)] = &[
    #[cfg(windows)]
    ("maapetit.close_game", close_game::run),
    ("LogMessageAction", |_, args| message::log(args)),
    ("maapetit.custom_movement", movement::run),
    ("maapetit.game_key", key::run),
    ("PressConfiguredKeyAction", key::run),
    ("maapetit.click_recognized", key::click),
    // Settings nodes carry pipeline overrides. Running them has no side effects.
    ("maapetit.feature_settings", |_, _| true),
];
