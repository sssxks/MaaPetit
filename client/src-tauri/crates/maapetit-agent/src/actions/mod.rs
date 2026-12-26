mod message;

use maa_framework::{MaaResult, agent_server::AgentServer, custom::FnAction};

pub(super) fn register() -> MaaResult<()> {
    AgentServer::register_custom_action(
        "LogMessageAction",
        Box::new(FnAction::new(|_, args| message::log(args))),
    )?;
    // Settings nodes carry pipeline overrides. Running them has no side effects.
    AgentServer::register_custom_action(
        "maapetit.feature_settings",
        Box::new(FnAction::new(|_, _| true)),
    )
}
