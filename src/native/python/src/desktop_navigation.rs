use petit_task::desktop_navigation::{self, LandmarkMatch, Progress};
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
    desktop_navigation::motion_stall(previous, motion, coast_ahead, following_pier)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(patrol_landmark_progress, m)?)?;
    m.add_function(wrap_pyfunction!(patrol_motion_stall, m)?)
}
