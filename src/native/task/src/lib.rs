//! Task payloads shared by the desktop agent and native clients.
mod coastal;
mod coastal_run;
pub mod creature;
mod dishes;
mod fishing;
mod flower;
pub mod harvest;
mod patrol;
mod placement;
mod recast;
mod species;
mod target;

pub use coastal::{Action as CastAction, Cast, CastTiming, Observation as CastObservation};
pub use coastal_run::{CatchPage, Command, End, Gear, Mode, PatrolLimits, Report, Request, Run, Scan};
pub use dishes::{
    DishInventory, DishScan, DishStock, Paging, PriceQueue, PriceRead, ServingPage, ServingPicker,
    dish_amount, dish_checks, read_while_releasing, scan_inventory, scan_servings, verify_prices,
    with_price_queue,
};
pub use fishing::{BiteAction, BiteWait, PULSE_MS, Pull, RELEASE_MS, Reel, ReelAction, Tension};
pub use flower::{MAX_SIDE, Plan, prepare as prepare_flowers, stock as flower_stock};
pub use patrol::{Intent, Patrol, PierEdge, Shore, TargetLock};
pub use placement::next as next_placement;
pub use recast::{Nearest, RouteRecast};
pub use species::{FishRarity, FishSpecies};
pub use target::{Action as TargetAction, Outcome as TargetOutcome, Reporting, Target};
