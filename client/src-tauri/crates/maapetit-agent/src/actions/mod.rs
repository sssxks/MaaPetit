#[cfg(windows)]
mod angling;
#[cfg(windows)]
mod assist;
#[cfg(windows)]
mod beach;
mod claim;
#[cfg(windows)]
mod close_game;
#[cfg(windows)]
mod color_template;
#[cfg(windows)]
mod cv;
#[cfg(windows)]
mod flower;
#[cfg(windows)]
mod glen;
#[cfg(windows)]
mod harvest;
mod input;
mod inspect;
#[cfg(windows)]
mod journal;
mod key;
mod message;
mod movement;
#[cfg(windows)]
mod recovery;
#[cfg(windows)]
mod shop;
#[cfg(windows)]
pub(crate) mod start_game;
mod template;
#[cfg(windows)]
mod tree;
#[cfg(windows)]
mod viewport;
mod vision;
mod zh;

use maa_framework::{context::Context, custom::ActionArgs};

type Action = fn(&Context, &ActionArgs<'_>) -> bool;

pub(super) fn register_recognition() -> maa_framework::MaaResult<()> {
    use maa_framework::{agent_server::AgentServer, custom::FnRecognition};
    AgentServer::register_custom_recognition(
        "maapetit.ui_template",
        Box::new(FnRecognition::new(|_, args| template::recognize(args))),
    )
}

pub(super) const ACTIONS: &[(&str, Action)] = &[
    #[cfg(windows)]
    ("maapetit.exploration", assist::run),
    #[cfg(windows)]
    ("maapetit.beachcombing", beach::run),
    #[cfg(windows)]
    ("maapetit.coastal_fishing", angling::run),
    #[cfg(windows)]
    ("maapetit.inland_lake_fishing", angling::run),
    #[cfg(windows)]
    ("maapetit.bazaar_bridge_fishing", angling::run),
    #[cfg(windows)]
    ("maapetit.flower_placement", flower::run),
    #[cfg(windows)]
    ("maapetit.tree_chopping", tree::run),
    #[cfg(windows)]
    ("maapetit.start_game", start_game::run),
    #[cfg(windows)]
    ("maapetit.close_game", close_game::run),
    ("maapetit.claim_footprints", claim::footprints),
    ("maapetit.claim_encyclopedia", claim::encyclopedia),
    ("maapetit.claim_bazaar_daily", claim::bazaar),
    #[cfg(windows)]
    ("maapetit.glen_auto_select_daily_fish", glen::run),
    #[cfg(windows)]
    ("maapetit.glenn_food", glen::food::run),
    #[cfg(windows)]
    ("maapetit.shop_item_scan", shop::run),
    #[cfg(windows)]
    ("maapetit.shop_bulk_buy", shop::bulk_buy),
    #[cfg(windows)]
    ("maapetit.star_visit", claim::star_visit),
    #[cfg(windows)]
    ("maapetit.auto_recovery", recovery::run),
    #[cfg(windows)]
    ("maapetit.redeem_codes", claim::redeem::run),
    ("maapetit.open_meteors", claim::open_meteors),
    ("maapetit.claim_mail", claim::mail),
    ("maapetit.claim_events", claim::events),
    ("InspectUIAction", inspect::run),
    ("LogMessageAction", |_, args| message::log(args)),
    ("maapetit.custom_movement", movement::run),
    ("maapetit.game_key", key::run),
    ("PressConfiguredKeyAction", key::run),
    ("maapetit.click_recognized", key::click),
    // Settings nodes carry pipeline overrides. Running them has no side effects.
    ("maapetit.feature_settings", |_, _| true),
];
