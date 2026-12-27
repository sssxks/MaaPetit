mod aim;
mod beacon;
mod bite;
mod bobber;
mod catch;
mod color;
mod correlation;
mod detection;
mod fishing;
mod flower;
mod food;
mod heading;
mod inventory;
mod landing;
mod line;
mod morphology;
mod navigation;
#[cfg(target_arch = "aarch64")]
mod planar;
mod reticle;
mod shore;
mod targets;
mod tensor;
mod tools;
mod viewport;

pub use aim::{Center, ROD_BUTTON, aim_offset, aligned, aligned_boxes, drag, drag_offset};
pub use beacon::{RADIUS as BEACON_RADIUS, near_beacon};
pub use bite::{
    BITE_CC_THRESHOLD, BITE_SCALES, BITE_SEARCH_ROI, BITE_SQ_THRESHOLD, BiteHit, BiteIcons,
    BiteProbe,
};
pub use bobber::{Bobber, Dip};
pub use catch::{
    BAND_LEN, Reader as CatchReader, TOAST_WIDTH, WIDE_BAND_LEN, bounds as catch_bounds,
    line_input as catch_input,
};
pub use color::bgr_to_hsv;
pub use detection::{
    FISH_SCORE_FLOOR, Fish, FishOutput, Label, coastal_shadows, fish as detect_fish,
    reticle as classify_reticle,
};
pub use fishing::{
    DesktopFishing, HookSample, Observation as FishingObservation, ToolCue, exhausted,
    observe as observe_fishing, observe_hook, rod_ready, tool_cue,
};
pub use flower::{
    BOTTOM_SHADE_Y, DRAG_BOTTOM, DRAG_SIDE, DRAG_TOP, DragArea, HEADER_BOTTOM, clear_of_controls,
    drag_limits, occlusion, over_load_meter, pickup, reachable as can_reach_tile,
};
pub use food::{
    FoodGrid, FoodSlot, FoodView, LineReader, RecipeNames, Serving, dish_stamina, unit_price,
};
pub use heading::{Heading, fish_heading};
pub use inventory::{Card, DOCK_TOP, boxes as inventory_boxes, card};
pub use landing::{LandingPrompt, landing_prompt};
pub use line::{Alphabet, TextCrop, TextLine, ctc};
pub use navigation::{
    Gesture, STICK, STICK_RADIUS, Terrain, eat, face, joystick_active, turn, walk,
};
pub use reticle::{
    Candidate as ReticleCandidate, Detector as ReticleDetector, State as ReticleState,
};
pub use shore::{
    AREA, Coast, Edge, Tensor, VIEW_BYTES, boundaries, desktop_mask as desktop_shore_mask,
    mask as shore_mask, measure as measure_shore, preprocess as preprocess_shore, touch_boundaries,
};
pub use targets::{OutOfReach, near_sea, reachable as reachable_fish, water_target};
pub use tensor::{bobber as bobber_tensor, fish as fish_tensor, fish_rgb};
pub use tools::{
    ASSIST_DIM_ROD_BITE_CC_THRESHOLD, ASSIST_DIM_ROD_BITE_SQ_THRESHOLD, DIM_ROD_CC_THRESHOLD,
    DIM_ROD_MIN_BRIGHTNESS, ROD_ACTION_ACTIVE_ROI, ROD_ACTION_CC_THRESHOLD, ROD_ACTION_ROI,
    ROD_ACTION_SCALES, RodGlyphs, TOOL_TAB_BOTTOM, TOOL_TAB_CC_THRESHOLD, TOOL_TAB_ROI,
    TOOL_TAB_SQ_THRESHOLD, ToolTab,
};
pub use viewport::desktop_view;
