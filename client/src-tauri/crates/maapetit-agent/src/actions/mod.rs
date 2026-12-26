#[cfg(windows)]
mod close_game;
mod input;
mod message;
mod movement;

use maa_framework::{agent_server::AgentServer, custom::FnAction, MaaResult};

pub(super) fn register() -> MaaResult<()> {
    #[cfg(windows)]
    AgentServer::register_custom_action(
        "maapetit.close_game",
        Box::new(FnAction::new(close_game::run)),
    )?;
    AgentServer::register_custom_action(
        "LogMessageAction",
        Box::new(FnAction::new(|_, args| message::log(args))),
    )?;
    AgentServer::register_custom_action(
        "maapetit.custom_movement",
        Box::new(FnAction::new(movement::run)),
    )?;
    // Settings nodes carry pipeline overrides. Running them has no side effects.
    AgentServer::register_custom_action(
        "maapetit.feature_settings",
        Box::new(FnAction::new(|_, _| true)),
    )
}
