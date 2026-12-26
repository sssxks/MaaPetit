//! Native game-day statistics. The host supplies the account and task identity.
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CatchKind {
    Fishing,
    Shore,
    Insect,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Rarity {
    #[default]
    Normal,
    Purple,
    Gold,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catch {
    pub name: Option<String>,
    pub rarity: Rarity,
    pub radiant: bool,
    pub is_new: bool,
    /// Gold edge fishing event, independent of the species rarity.
    pub is_gold: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FishingEvent {
    Cast,
    Eat,
    Escape,
    Timeout,
    RedPause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionEnd {
    Completed,
    Interrupted,
    Stopped,
    Failed,
}
mod session;
mod store;
pub use session::{catch_day, CatchSession};
