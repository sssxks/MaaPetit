//! Marshal the mutable Python dataclasses at each call so replace(), cache
//! loads, and six-pond adjustments all operate on the same state.
use petit_game::{
    FlickAxis, FlickChange, FlickChangeDetector, FlickDirection, FlickFitError, FlickModel,
    FlickMotion, FlickObservation, FlickSample, FlickSkip, FlickTrial,
};
use pyo3::{
    exceptions::{PyOverflowError, PyZeroDivisionError},
    prelude::*,
};

pub(super) type Axis = (f64, f64, f64, f64, f64, f64, f64, u64, f64);
type Detector = (Vec<(f64, f64, i64)>, Option<Axis>);
type Sample = (i64, f64, f64, f64, f64, bool, f64, f64);
type Weighted = (Sample, Option<f64>);
type Report = (&'static str, f64, f64, Option<Axis>, Detector);
type Measurement = (Sample, f64, bool, bool);

pub(super) fn axis(
    (weight, weight_sq, az, azz, b, bz, residual_scale, accepted_casts, x_second): Axis,
) -> FlickAxis {
    FlickAxis {
        weight,
        weight_sq,
        az,
        azz,
        b,
        bz,
        residual_scale,
        accepted_casts,
        x_second,
    }
}
fn fields(a: FlickAxis) -> Axis {
    (
        a.weight,
        a.weight_sq,
        a.az,
        a.azz,
        a.b,
        a.bz,
        a.residual_scale,
        a.accepted_casts,
        a.x_second,
    )
}
fn sample(
    ((u, d, z, expected, sigma, direct, frame_span, perspective), quality_override): Weighted,
) -> FlickSample {
    FlickSample {
        u,
        d,
        z,
        expected,
        sigma,
        direct,
        frame_span,
        perspective,
        quality_override,
    }
}
fn detector((evidence, candidate): Detector) -> FlickChangeDetector {
    FlickChangeDetector::from_evidence(&evidence, candidate.map(axis))
}
fn state(d: &FlickChangeDetector) -> Detector {
    (d.evidence().to_vec(), d.candidate.map(fields))
}
fn label(change: FlickChange) -> &'static str {
    match change {
        FlickChange::Cold => "cold",
        FlickChange::Stable => "stable",
        FlickChange::Suspect => "suspect",
        FlickChange::Candidate => "candidate",
        FlickChange::Confirmed => "confirmed",
    }
}
fn direction(vertical: bool) -> FlickDirection {
    if vertical {
        FlickDirection::Y
    } else {
        FlickDirection::X
    }
}
fn fit_error(error: FlickFitError) -> PyErr {
    match error {
        FlickFitError::Overflow => PyOverflowError::new_err("flick statistic overflow"),
        FlickFitError::ZeroDivision => PyZeroDivisionError::new_err("float division by zero"),
    }
}
fn nonzero(value: f64) -> PyResult<()> {
    if value == 0. {
        Err(PyZeroDivisionError::new_err("float division by zero"))
    } else {
        Ok(())
    }
}

#[pyfunction]
fn flick_normalized_z(y: f64) -> f64 {
    FlickTrial::normalized_z(y)
}
#[pyfunction]
fn flick_plan_z(start: f64, aim: f64, height: f64) -> PyResult<f64> {
    nonzero(height)?;
    Ok(FlickTrial::plan_z(start, aim, height))
}
#[pyfunction]
fn flick_quality(expected: f64, sigma: f64) -> PyResult<f64> {
    if [expected, sigma]
        .into_iter()
        .any(|x| x.is_finite() && (x * x).is_infinite())
    {
        return Err(fit_error(FlickFitError::Overflow));
    }
    nonzero(expected * expected + sigma * sigma)?;
    Ok(FlickSample::measurement_quality(expected, sigma))
}
#[pyfunction]
fn flick_coupling(a: Axis) -> f64 {
    axis(a).coupling()
}
#[pyfunction]
fn flick_effective(a: Axis) -> f64 {
    axis(a).effective()
}
#[pyfunction]
fn flick_predict(a: Axis, z: f64) -> (f64, f64) {
    axis(a).predict(z)
}
#[pyfunction]
fn flick_confidence(a: Axis, z: f64) -> u8 {
    axis(a).confidence(z)
}
#[pyfunction]
fn flick_valid(a: Axis, vertical: bool) -> bool {
    axis(a).valid(direction(vertical))
}
#[pyfunction]
fn flick_rescaled(a: Axis, ratio: f64) -> Axis {
    fields(axis(a).rescaled(ratio))
}
#[pyfunction]
fn flick_update(a: Axis, s: Weighted, z: f64, horizontal: bool) -> PyResult<(Axis, f64)> {
    let mut a = axis(a);
    let s = sample(s);
    let w = a.update(&s, z, direction(!horizontal)).map_err(fit_error)?;
    Ok((fields(a), w))
}
#[pyfunction]
fn flick_observe(
    d: Detector,
    a: Axis,
    s: Weighted,
    z: f64,
    success: bool,
) -> PyResult<(&'static str, Detector)> {
    let mut d = detector(d);
    let a = axis(a);
    let s = sample(s);
    if a.effective() >= 2. {
        nonzero(s.u as f64)?;
    }
    let change = d.observe(&a, &s, z, success);
    Ok((label(change), state(&d)))
}

fn model(axes: [Axis; 2], detectors: [Detector; 2]) -> FlickModel {
    FlickModel {
        axes: axes.map(axis),
        detectors: detectors.map(detector),
    }
}
#[pyfunction]
fn flick_snapshot(axes: [Axis; 2], detectors: [Detector; 2]) -> ([Axis; 2], [bool; 2]) {
    let trial = model(axes, detectors).snapshot();
    (trial.frozen.map(fields), trial.uncertain)
}
#[pyfunction]
fn flick_commit(
    axes: [Axis; 2],
    detectors: [Detector; 2],
    best: [Option<Weighted>; 2],
    success: bool,
) -> PyResult<[Option<Report>; 2]> {
    let mut model = model(axes, detectors);
    let trial = FlickTrial {
        best: best.map(|s| s.map(sample)),
        ..Default::default()
    };
    for (axis, s) in model.axes.iter().zip(trial.best) {
        if let Some(s) = s
            && (success || axis.effective() >= 2.)
        {
            nonzero(s.u as f64)?;
        }
    }
    let reports = model.commit(&trial, success);
    if let Some(error) = reports.iter().flatten().find_map(|r| r.error) {
        return Err(fit_error(error));
    }
    Ok(std::array::from_fn(|i| {
        let r = reports[i]?;
        let changed = r.updated || r.change == FlickChange::Confirmed;
        Some((
            label(r.change),
            r.weight,
            r.effective,
            changed.then(|| fields(model.axes[i])),
            state(&model.detectors[i]),
        ))
    }))
}

#[pyfunction]
fn flick_gain(a: Axis, vertical: bool, z: f64) -> PyResult<f64> {
    let trial = FlickTrial {
        frozen: [axis(a); 2],
        ..Default::default()
    };
    let gain = trial.gain(direction(vertical), z);
    if gain.is_infinite() {
        return Err(PyZeroDivisionError::new_err("float division by zero"));
    }
    Ok(gain)
}
#[pyfunction]
fn flick_trial_confidence(a: Axis, vertical: bool, z: f64, uncertain: bool) -> u8 {
    FlickTrial {
        frozen: [axis(a); 2],
        uncertain: [uncertain; 2],
        ..Default::default()
    }
    .confidence(direction(vertical), z)
}
#[pyfunction]
fn flick_perspective(
    frozen: [Axis; 2],
    start: f64,
    aim: f64,
    dy: i64,
    scale: f64,
    width: f64,
    z: f64,
) -> PyResult<f64> {
    let trial = FlickTrial {
        frozen: frozen.map(axis),
        ..Default::default()
    };
    if dy != 0 && trial.frozen.iter().all(|a| a.weight != 0.) {
        nonzero(width)?;
    }
    Ok(trial.perspective(start, aim, dy, scale, width, z))
}

#[derive(FromPyObject)]
pub(super) struct Observation {
    frame_id: i64,
    captured_at: f64,
    track_epoch: i64,
    reticle_xy: [f64; 2],
    fish_xy: [f64; 2],
    pub(super) reticle_state: String,
    association_valid: bool,
}
impl From<Observation> for FlickObservation {
    fn from(o: Observation) -> Self {
        Self {
            frame_id: o.frame_id,
            captured_at: o.captured_at,
            track_epoch: o.track_epoch,
            reticle_xy: o.reticle_xy,
            fish_xy: o.fish_xy,
            red: o.reticle_state == "red",
            association_valid: o.association_valid,
        }
    }
}
#[derive(FromPyObject)]
pub(super) struct Motion {
    before: Observation,
    sent: [i64; 2],
    aim_y: f64,
    frame_h: f64,
    vertical_scale: f64,
    expected: [f64; 2],
    direct: bool,
    probing: bool,
    retry: bool,
    speed: [f64; 2],
    perspective: f64,
}

impl From<Motion> for FlickMotion {
    fn from(m: Motion) -> Self {
        Self {
            before: m.before.into(),
            sent: m.sent,
            aim_y: m.aim_y,
            frame_h: m.frame_h,
            vertical_scale: m.vertical_scale,
            expected: m.expected,
            direct: m.direct,
            probing: m.probing,
            retry: m.retry,
            speed: m.speed,
            perspective: m.perspective,
        }
    }
}

#[pyfunction]
fn flick_settle(
    frozen: [Axis; 2],
    best: [Option<Weighted>; 2],
    m: Motion,
    after: Observation,
) -> PyResult<(Option<&'static str>, [Option<Measurement>; 2])> {
    let mut trial = FlickTrial {
        frozen: frozen.map(axis),
        best: best.map(|s| s.map(sample)),
        ..Default::default()
    };
    let motion = m.into();
    match trial.settle(&motion, &after.into()) {
        Err(FlickSkip::Discontinuous) => Ok((Some("匹配歧义或目标不连续"), [None; 2])),
        Err(FlickSkip::RedOrProbe) => Ok((Some("红圈/微扫/重试"), [None; 2])),
        Err(FlickSkip::ZeroScale) => Err(PyZeroDivisionError::new_err("float division by zero")),
        Ok(measurements) => Ok((
            None,
            measurements.map(|measurement| {
                let m = measurement?;
                let s = m.sample;
                Some((
                    (
                        s.u,
                        s.d,
                        s.z,
                        s.expected,
                        s.sigma,
                        s.direct,
                        s.frame_span,
                        s.perspective,
                    ),
                    m.predicted,
                    m.valid,
                    m.selected,
                ))
            }),
        )),
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(flick_normalized_z, m)?)?;
    m.add_function(wrap_pyfunction!(flick_plan_z, m)?)?;
    m.add_function(wrap_pyfunction!(flick_quality, m)?)?;
    m.add_function(wrap_pyfunction!(flick_coupling, m)?)?;
    m.add_function(wrap_pyfunction!(flick_effective, m)?)?;
    m.add_function(wrap_pyfunction!(flick_predict, m)?)?;
    m.add_function(wrap_pyfunction!(flick_confidence, m)?)?;
    m.add_function(wrap_pyfunction!(flick_valid, m)?)?;
    m.add_function(wrap_pyfunction!(flick_rescaled, m)?)?;
    m.add_function(wrap_pyfunction!(flick_update, m)?)?;
    m.add_function(wrap_pyfunction!(flick_observe, m)?)?;
    m.add_function(wrap_pyfunction!(flick_snapshot, m)?)?;
    m.add_function(wrap_pyfunction!(flick_commit, m)?)?;
    m.add_function(wrap_pyfunction!(flick_gain, m)?)?;
    m.add_function(wrap_pyfunction!(flick_trial_confidence, m)?)?;
    m.add_function(wrap_pyfunction!(flick_perspective, m)?)?;
    m.add_function(wrap_pyfunction!(flick_settle, m)?)?;
    Ok(())
}
