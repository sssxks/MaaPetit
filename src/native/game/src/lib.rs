//! Translate game views into task observations and commands into physical
//! input. Platform APIs, model execution and foreign pointers stay in hosts.
mod catch;
mod escape;
mod food;
mod motion;
mod pc;
mod shop;
mod touch;

pub use catch::catch_reader;
pub use escape::Escape;
pub use food::{Dish, FoodDevice, FoodInventory, FoodJob, FoodSelection, FoodShop};
pub use motion::{FishMotion, Swim};
pub use pc::bank::CastWater;
pub use pc::camera::AimCamera;
pub use pc::flick::{
    FlickAxis, FlickChange, FlickChangeDetector, FlickDirection, FlickFitError, FlickMeasurement,
    FlickModel, FlickMotion, FlickObservation, FlickReport, FlickSample, FlickSkip, FlickTrial,
};
pub use pc::pond::{
    POND_MAX_INTERVAL, POND_MAX_SPEED, PondControl, PondCurve, PondDisplacement, PondError,
    PondFeedback, PondFrame, PondMotion, PondResponse, PondStep, REST_SECONDS, SWIM_SECONDS,
    pond_packet_size, remaining_fraction,
};
pub use pc::response::AxisResponse;
pub use pc::servo::{
    CenterNudge, CenterTarget, Centering, Correction, GainObservation, ProbeFrame, ProbePlan,
    ReticleCalibration, ReticleControl, ReticleProbe, ReticleResponse, reticle_chunks,
};
pub use pc::shadow::ShadowSensitivity;
pub use pc::steering::{
    Bend, Course, LandmarkMatch, Pace, Progress, StraightTicks, Turn, Water, motion_stall,
};
pub use pc::swim::{SwimSource, SwimTrack};
pub use pc::tree::{TreeRoadFit, align_tree_tiles, fit_tree_road};
pub use pc::verification::{CoastalReach, Verify};
pub use pc::{Approach, Sightings};
pub use shop::{
    OcrBox, detect_yellow_selection_box, extract_selected_card_item_name, extract_shop_item_name,
};
pub use touch::{AimFrame, FrameAction, Input, Session, input};
