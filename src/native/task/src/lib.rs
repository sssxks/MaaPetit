//! Task payloads shared by the desktop agent and native clients.
mod catch_watch;
mod coastal;
mod coastal_run;
mod creature;
mod dishes;
mod fishing;
mod flower;
mod harvest;
mod patrol;
mod placement;
mod recast;
mod species;
mod target;

pub use catch_watch::CatchWatch;
pub use coastal::{Action as CastAction, Cast, CastTiming, Observation as CastObservation};
pub use coastal_run::{
    CatchPage, Command, End, Gear, Mode, PatrolLimits, Report, Request, Run, Scan,
};
pub use creature::{
    AliasesByLanguage, Catalog as CreatureCatalog, Creature, HandbookEntry, Kind as CreatureKind,
    compact as compact_creature_name, handbook, harvest_aliases,
};
pub use dishes::{
    DishInventory, DishScan, DishStock, Paging, PriceQueue, PriceRead, ServingPage, ServingPicker,
    dish_amount, dish_checks, read_while_releasing, scan_inventory, scan_servings, verify_prices,
    with_price_queue,
};
pub use fishing::{BiteAction, BiteWait, PULSE_MS, Pull, RELEASE_MS, Reel, ReelAction, Tension};
pub use flower::{MAX_SIDE, Plan, prepare as prepare_flowers, stock as flower_stock};
pub use harvest::state::{
    DEDUP as DIALOGUE_DEDUP_WINDOW, Decision as HarvestDecision, Marks as CatchMarks,
    RECENT as RECENT_CATCH_WINDOW, REEMIT as BOTTOM_REEMIT_GUARD, RESET as TOAST_RESET_GRACE,
    Recent as RecentCatch, SUPPRESS as FISH_SUPPRESS_WINDOW, Signature as ToastSignature,
    Stack as ToastStack, Watcher as HarvestWatcher, glyph as toast_glyph,
};
pub use harvest::{
    Badge as HarvestBadge, Desktop as DesktopHarvest, Hit as HarvestHit,
    Materials as HarvestMaterials, Observation as HarvestObservation, Resident as ResidentHarvest,
    Rows as HarvestRows, Slot as HarvestSlot, desktop_dialogue, desktop_lines, trim_ocr,
};
pub use patrol::{Intent, Patrol, PierEdge, Shore, TargetLock};
pub use placement::next as next_placement;
pub use recast::{Nearest, RouteRecast};
pub use species::{FishRarity, FishSpecies};
pub use target::{Action as TargetAction, Outcome as TargetOutcome, Reporting, Target};
