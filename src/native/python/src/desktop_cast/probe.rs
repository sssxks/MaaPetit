//! Convert the legacy phase tuple at the Python boundary. All point
//! selection, gain limits and sweep transitions are in petit-game.
use petit_game::{ProbeFrame, ProbePlan, ReticleProbe};
use petit_hud::ReticleState;
use pyo3::{exceptions::PyValueError, prelude::*, types::PyTuple};

type Point = (f64, f64);
type Sweep = (Point, f64, u8);

pub(super) fn phase((anchor, scale, step): Sweep) -> PyResult<ReticleProbe> {
    ReticleProbe::at(anchor.into(), scale, step)
        .ok_or_else(|| PyValueError::new_err("invalid reticle probe index"))
}

#[derive(IntoPyObject)]
enum Decision {
    #[pyo3(transparent)]
    State(&'static str),
    #[pyo3(transparent)]
    Move(Sweep),
}

#[pyfunction]
#[pyo3(signature = (previous, fish, ring, following, flick, bank_distance, stale))]
fn next_probe(
    previous: Option<Sweep>,
    fish: (f64, f64, bool),
    ring: (&str, f64),
    following: bool,
    flick: bool,
    bank_distance: Option<f64>,
    stale: bool,
) -> PyResult<Decision> {
    let frame = ProbeFrame {
        fish: [fish.0, fish.1],
        large: fish.2,
        state: match ring.0 {
            "miss" => ReticleState::Miss,
            "red" => ReticleState::Red,
            "hit" => ReticleState::Hit,
            _ => ReticleState::Unknown,
        },
        distance: ring.1,
        following,
        flick,
        bank_distance,
        stale,
    };
    Ok(
        match ReticleProbe::plan(previous.map(phase).transpose()?, frame) {
            ProbePlan::Track => Decision::State("track"),
            ProbePlan::Keep => Decision::State("keep"),
            ProbePlan::Lost => Decision::State("lost"),
            ProbePlan::Exhausted => Decision::State("exhausted"),
            ProbePlan::Move(probe) => {
                Decision::Move((probe.anchor.into(), probe.scale, probe.step()))
            }
        },
    )
}

#[pyfunction]
fn probe_point(sweep: Sweep) -> PyResult<Point> {
    Ok(phase(sweep)?.point().into())
}

#[pyfunction]
fn fixed_probe_move(point: Point, ring: Point, gains: Point) -> (i32, i32) {
    ReticleProbe::fixed_move(point.into(), ring.into(), gains.into()).into()
}

#[pyfunction]
fn bank_probe_move(
    sweep: Sweep,
    fish: Point,
    bank: Point,
    ring: Point,
    gains: Point,
) -> PyResult<Option<(i32, i32)>> {
    Ok(phase(sweep)?
        .along_bank(fish.into(), bank.into())
        .map(|point| fixed_probe_move(point.into(), ring, gains)))
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let offsets = ReticleProbe::OFFSETS.map(|[x, y]| (x, y));
    m.add("MICRO_SWEEP_OFFSETS", PyTuple::new(m.py(), offsets)?)?;
    m.add_function(wrap_pyfunction!(next_probe, m)?)?;
    m.add_function(wrap_pyfunction!(probe_point, m)?)?;
    m.add_function(wrap_pyfunction!(fixed_probe_move, m)?)?;
    m.add_function(wrap_pyfunction!(bank_probe_move, m)?)
}
