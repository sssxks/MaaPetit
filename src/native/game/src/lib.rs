//! Translate game views into task observations and commands into physical
//! input. Platform APIs, model execution and foreign pointers stay in hosts.
mod food;
mod pc;
pub mod shop;
mod touch;

pub use food::{Dish, FoodDevice, FoodInventory, FoodJob, FoodSelection, FoodShop};
pub use pc::steering::{
    Bend, Course, LandmarkMatch, Pace, Progress, StraightTicks, Turn, Water, motion_stall,
};
pub use pc::verification::{Escape, Verify};
pub use pc::{Approach, Sightings};
pub use touch::{AimFrame, Input, Session, input};
