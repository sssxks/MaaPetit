use petit_game::{Bend, Course, LandmarkMatch, Pace, Progress, StraightTicks, Turn, Water};
use pyo3::prelude::*;

#[pyfunction]
fn patrol_landmark_progress(
    observation: (bool, usize, f64, f64, f64),
    walked_s: f64,
    legacy: bool,
    warned: bool,
) -> &'static str {
    let (matched, inliers, dy_px, dx_px, angle_deg) = observation;
    if !matched {
        return "check";
    }
    let landmarks = LandmarkMatch {
        inliers,
        dy_px,
        dx_px,
        angle_deg,
    };
    match landmarks.progress(walked_s, legacy, warned) {
        Progress::KeepChecking => "check",
        Progress::Warn => "warn",
        Progress::TurnAround => "turn",
    }
}

#[pyfunction]
fn patrol_motion_stall(
    previous: u32,
    motion: f64,
    coast_ahead: bool,
    following_pier: bool,
) -> (u32, bool) {
    petit_game::motion_stall(previous, motion, coast_ahead, following_pier)
}

#[pyfunction]
#[pyo3(signature = (ocean_left, error_px, previous_px, *, legacy=false, front_ocean_ratio=0.0, corridor_ratio=0.0, ahead_x_px=None, side_x_px=None))]
#[expect(
    clippy::too_many_arguments,
    reason = "Expose named Python keywords and group them into typed steering observations at the boundary"
)]
fn patrol_shoreline_turn(
    ocean_left: bool,
    error_px: f64,
    previous_px: f64,
    legacy: bool,
    front_ocean_ratio: f64,
    corridor_ratio: f64,
    ahead_x_px: Option<f64>,
    side_x_px: Option<f64>,
) -> (f64, bool, bool, i32) {
    let bend = Bend {
        front_ocean_ratio,
        corridor_ratio,
        ahead_x_px,
        side_x_px,
    };
    let corrected = bend.correct_px(ocean_left, error_px, legacy);
    let turn = Turn::shoreline(ocean_left, corrected, previous_px, legacy);
    (corrected, turn.pivot, turn.seaward, turn.yaw_delta)
}

#[pyfunction]
fn patrol_contour_turn(ocean_left: bool, bearing_deg: f64, previous_deg: f64) -> (bool, bool, i32) {
    let turn = Turn::contour(ocean_left, bearing_deg, previous_deg);
    (turn.pivot, turn.seaward, turn.yaw_delta)
}

#[pyfunction]
fn patrol_nudge_budget(
    contour: bool,
    repeated_stall: bool,
    since_nudge_s: f64,
    cooldown_s: f64,
    ocean_ratio: f64,
    corridor_ratio: f64,
    shore_distance_px: Option<f64>,
) -> (u8, f64) {
    Water {
        ocean_ratio,
        corridor_ratio,
    }
    .nudge_budget(
        contour,
        repeated_stall,
        since_nudge_s,
        cooldown_s,
        shore_distance_px,
    )
}

#[pyfunction]
#[pyo3(signature = (*, ocean_ratio, corridor_ratio, straight_ticks, running, can_run, pier_seen=false, bypassing_pier=false, always=false, error_px=None, contour=None, includes_current=false))]
#[expect(
    clippy::too_many_arguments,
    reason = "Expose named Python keywords and group them into typed steering observations at the boundary"
)]
fn patrol_sprint(
    ocean_ratio: f64,
    corridor_ratio: f64,
    straight_ticks: u32,
    running: bool,
    can_run: bool,
    pier_seen: bool,
    bypassing_pier: bool,
    always: bool,
    error_px: Option<f64>,
    contour: Option<(f64, f64, f64)>,
    includes_current: bool,
) -> (u32, bool) {
    let course = match contour {
        Some((bearing_deg, preview_deg, lane_distance_px)) => Course::Contour {
            bearing_deg,
            preview_deg,
            lane_distance_px,
        },
        None => Course::Shoreline { error_px },
    };
    let ticks = if includes_current {
        StraightTicks::IncludingCurrent(straight_ticks)
    } else {
        StraightTicks::Previous(straight_ticks)
    };
    course.sprint(
        Water {
            ocean_ratio,
            corridor_ratio,
        },
        ticks,
        Pace {
            running,
            can_run,
            pier_seen,
            bypassing_pier,
            always,
        },
    )
}

#[pyfunction]
fn align_tree_tiles(known: Vec<(f64, u32)>, seen: Vec<f64>) -> f64 {
    petit_game::align_tree_tiles(known.into_iter(), &seen)
}

type Point = (f64, f64);

#[pyfunction]
fn fit_tree_road(points: Vec<Point>) -> Option<(f64, f64, Vec<Point>)> {
    let road = petit_game::fit_tree_road(&points)?;
    Some((road.center_y, road.slope, road.inliers))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(align_tree_tiles, m)?)?;
    m.add_function(wrap_pyfunction!(fit_tree_road, m)?)?;
    m.add_function(wrap_pyfunction!(patrol_shoreline_turn, m)?)?;
    m.add_function(wrap_pyfunction!(patrol_contour_turn, m)?)?;
    m.add_function(wrap_pyfunction!(patrol_nudge_budget, m)?)?;
    m.add_function(wrap_pyfunction!(patrol_sprint, m)?)?;
    m.add_function(wrap_pyfunction!(patrol_landmark_progress, m)?)?;
    m.add_function(wrap_pyfunction!(patrol_motion_stall, m)?)
}
