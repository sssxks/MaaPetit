use petit_task::recast::{self, Nearest};
use pyo3::{intern, prelude::*};

fn center(fish: &Bound<'_, PyAny>) -> PyResult<(f64, f64)> {
    let py = fish.py();
    Ok((
        fish.getattr(intern!(py, "cx"))?.extract()?,
        fish.getattr(intern!(py, "cy"))?.extract()?,
    ))
}

fn gold(fish: &Bound<'_, PyAny>) -> PyResult<bool> {
    fish.getattr(intern!(fish.py(), "is_gold"))?.is_truthy()
}

fn distance(fish: &Bound<'_, PyAny>) -> PyResult<f64> {
    fish.getattr(intern!(fish.py(), "dist_to_player"))?
        .extract()
}

fn nearest<'py>(
    fishes: &Bound<'py, PyAny>,
    mut search: Nearest<Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    for fish in fishes.try_iter()? {
        let fish = fish?;
        if !search.accepts(|| gold(&fish))? {
            continue;
        }
        search.consider(center(&fish)?, fish);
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
    nearest(fishes, Nearest::new(xy, max_distance, is_gold))
}

#[pyclass(module = "maapetit._native")]
struct RouteRecast {
    state: recast::RouteRecast<Py<PyAny>>,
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
            state: recast::RouteRecast {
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
        let Some(fish) = nearest(fishes, search)? else {
            return Ok(None);
        };
        let distance = distance(&fish)?;
        let ready = self.state.observe(fish.unbind(), walk, distance);
        Ok(ready.then(|| self.state.target.bind(fishes.py()).clone()))
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<RouteRecast>()?;
    m.add_function(wrap_pyfunction!(match_fish_shadow, m)?)
}
