use petit_game::{FishMotion, Swim};
use petit_task::Nearest;
use pyo3::{intern, prelude::*, types::PyTuple};

pub(super) fn center(fish: &Bound<'_, PyAny>) -> PyResult<(f64, f64)> {
    let py = fish.py();
    Ok((
        fish.getattr(intern!(py, "cx"))?.extract()?,
        fish.getattr(intern!(py, "cy"))?.extract()?,
    ))
}

pub(super) fn gold(fish: &Bound<'_, PyAny>) -> PyResult<bool> {
    fish.getattr(intern!(fish.py(), "is_gold"))?.is_truthy()
}

fn distance(fish: &Bound<'_, PyAny>) -> PyResult<f64> {
    fish.getattr(intern!(fish.py(), "dist_to_player"))?
        .extract()
}

pub(super) fn nearest<'py>(
    fishes: &Bound<'py, PyAny>,
    mut search: Nearest<Bound<'py, PyAny>>,
    reach: Option<petit_game::CoastalReach>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    for fish in fishes.try_iter()? {
        let fish = fish?;
        if !search.accepts(|| gold(&fish))? {
            continue;
        }
        let point = center(&fish)?;
        if let Some(limit) = reach
            && !limit.contains(point.1, distance(&fish)?)
        {
            continue;
        }
        search.consider(point, fish);
    }
    Ok(search.finish())
}

#[pyfunction]
#[pyo3(signature = (fishes, xy, *, max_distance, is_gold=None))]
fn match_fish_shadow<'py>(
    fishes: &Bound<'py, PyAny>,
    xy: (f64, f64),
    max_distance: f64,
    is_gold: Option<bool>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    nearest(fishes, Nearest::new(xy, max_distance, is_gold), None)
}

#[pyclass(module = "maapetit._native")]
struct RouteRecast {
    state: petit_task::RouteRecast<Py<PyAny>>,
}

#[pymethods]
impl RouteRecast {
    #[new]
    #[pyo3(signature = (target, start_walk, started_at, ready=false))]
    fn new(
        target: Bound<'_, PyAny>,
        start_walk: f64,
        started_at: f64,
        ready: bool,
    ) -> PyResult<Self> {
        let start_distance = distance(&target)?;
        Ok(Self {
            state: petit_task::RouteRecast {
                target: target.unbind(),
                start_distance,
                start_walk,
                started_at,
                ready,
            },
        })
    }

    #[getter]
    fn target(&self, py: Python<'_>) -> Py<PyAny> {
        self.state.target.clone_ref(py)
    }
    #[getter]
    fn start_distance(&self) -> f64 {
        self.state.start_distance
    }
    #[getter]
    fn start_walk(&self) -> f64 {
        self.state.start_walk
    }
    #[getter]
    fn started_at(&self) -> f64 {
        self.state.started_at
    }
    #[getter]
    fn ready(&self) -> bool {
        self.state.ready
    }

    fn expired(&self, walk: f64, now: f64) -> bool {
        self.state.expired(walk, now)
    }

    fn observe<'py>(
        &mut self,
        fishes: &Bound<'py, PyAny>,
        walk: f64,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let target = self.state.target.bind(fishes.py());
        let search = self.state.search(center(target)?, gold(target)?);
        let Some(fish) = nearest(fishes, search, None)? else {
            return Ok(None);
        };
        let distance = distance(&fish)?;
        let ready = self.state.observe(fish.unbind(), walk, distance);
        Ok(ready.then(|| self.state.target.bind(fishes.py()).clone()))
    }
}

type Vector = (f64, f64);
type Reversal = (u32, Option<Vector>, bool);
type Snapshot<'py> = (
    Vector,
    u32,
    Reversal,
    Bound<'py, PyTuple>,
    Bound<'py, PyTuple>,
);

#[pyfunction]
fn fish_motion<'py>(
    py: Python<'py>,
    now: f64,
    elapsed: f64,
    displacement: Option<Vector>,
    estimate: (Vector, u32),
    turn: Reversal,
    window: (Vec<Vector>, Vec<f64>),
) -> PyResult<Snapshot<'py>> {
    let (velocity, samples) = estimate;
    let (streak, reference, turned) = turn;
    let (history, times) = window;
    let previous = Swim {
        velocity,
        samples,
        reversal: reference.filter(|_| streak > 0).map(|v| (streak, v)),
        turned,
    };
    let n = history.len();
    let stamped = history.into_iter().enumerate().map(|(i, v)| {
        let t = if times.len() == n {
            times[i]
        } else {
            now - elapsed * (n - i) as f64
        };
        (v, t)
    });
    let mut motion = FishMotion::restore(previous, stamped);
    let swim = motion.observe(now, elapsed, displacement);
    let (streak, reference) = swim.reversal.map_or((0, None), |(n, v)| (n, Some(v)));
    Ok((
        swim.velocity,
        swim.samples,
        (streak, reference, swim.turned),
        PyTuple::new(py, motion.history().iter().map(|&(v, _)| v))?,
        PyTuple::new(py, motion.history().iter().map(|&(_, t)| t))?,
    ))
}

#[pyfunction]
fn fish_lead(velocity: Vector, samples: u32) -> Vector {
    Swim {
        velocity,
        samples,
        ..Swim::default()
    }
    .lead()
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(fish_motion, m)?)?;
    m.add_function(wrap_pyfunction!(fish_lead, m)?)?;
    m.add_class::<RouteRecast>()?;
    m.add_function(wrap_pyfunction!(match_fish_shadow, m)?)
}
