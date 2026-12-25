use crate::PlacementError;
use petit_flower::{
    Target,
    plan::{self, Checkpoint, INVALID_CONFIRMED, INVALID_PENDING, INVALID_RESERVE},
};
use pyo3::{
    prelude::*,
    types::{IntoPyDict, PyDict, PyInt, PyList},
};

#[pyclass(name = "Target", module = "maapetit._native", frozen, eq, hash)]
#[derive(PartialEq, Eq, Hash)]
pub(super) struct PyTarget(pub Target);

#[pymethods]
impl PyTarget {
    #[new]
    fn new(name: String, col: usize, row: usize) -> Self {
        Self(Target { name, col, row })
    }
    #[getter]
    fn name(&self) -> &str {
        &self.0.name
    }
    #[getter]
    fn col(&self) -> usize {
        self.0.col
    }
    #[getter]
    fn row(&self) -> usize {
        self.0.row
    }
    #[getter]
    fn label(&self) -> String {
        self.0.label()
    }
    fn index(&self, cols: usize) -> PyResult<usize> {
        self.0.index(cols).map_err(PlacementError::new_err)
    }
}

#[pyfunction]
fn flower_requirements<'py>(
    targets: Vec<Py<PyTarget>>,
    reserve: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let reserve = reserve
        .cast::<PyDict>()
        .map_err(|_| PlacementError::new_err(INVALID_RESERVE))?;
    if reserve
        .iter()
        .any(|(_, v)| !v.is_exact_instance_of::<PyInt>())
    {
        return Err(PlacementError::new_err(INVALID_RESERVE));
    }
    let counts = reserve
        .extract()
        .map_err(|_| PlacementError::new_err(INVALID_RESERVE))?;
    plan::requirements(targets.iter().map(|t| &t.get().0), &counts)
        .map_err(PlacementError::new_err)?
        .into_py_dict(reserve.py())
}

fn cell(value: &Bound<'_, PyAny>, error: &'static str) -> PyResult<usize> {
    if !value.is_exact_instance_of::<PyInt>() {
        return Err(PlacementError::new_err(error));
    }
    value.extract().map_err(|_| PlacementError::new_err(error))
}

fn checkpoint(
    layout: &Bound<'_, PyDict>,
    saved: Option<&Bound<'_, PyDict>>,
) -> PyResult<Checkpoint> {
    let Some(saved) = saved else {
        return Ok(Checkpoint::Missing);
    };
    let confirmed = saved.get_item("confirmed")?;
    let pending = saved.get_item("pending")?.filter(|v| !v.is_none());
    if !saved
        .get_item("layout")?
        .map(|v| v.eq(layout))
        .transpose()?
        .unwrap_or(false)
    {
        let unfinished = pending.is_some()
            || confirmed
                .map(|v| v.is_truthy())
                .transpose()?
                .unwrap_or(false);
        return Ok(Checkpoint::OtherLayout { unfinished });
    }
    let list = confirmed
        .as_ref()
        .and_then(|v| v.cast::<PyList>().ok())
        .ok_or_else(|| PlacementError::new_err(INVALID_CONFIRMED))?;
    let confirmed = list
        .iter()
        .map(|v| cell(&v, INVALID_CONFIRMED))
        .collect::<PyResult<_>>()?;
    let pending = pending.map(|v| cell(&v, INVALID_PENDING)).transpose()?;
    Ok(Checkpoint::Current { confirmed, pending })
}

#[pyfunction]
fn recover_flowers(
    targets: Vec<Py<PyTarget>>,
    layout: &Bound<'_, PyDict>,
    saved: Option<&Bound<'_, PyDict>>,
    resume: bool,
) -> PyResult<(Vec<usize>, Vec<usize>)> {
    let cols = layout
        .get_item("cols")?
        .ok_or_else(|| PlacementError::new_err(petit_flower::INVALID_LAYOUT))?;
    let recovery = plan::recover(
        targets.iter().map(|t| &t.get().0),
        super::dimension(&cols)?,
        checkpoint(layout, saved)?,
        resume,
    )
    .map_err(PlacementError::new_err)?;
    Ok((recovery.confirmed, recovery.remaining))
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyTarget>()?;
    m.add_function(wrap_pyfunction!(flower_requirements, m)?)?;
    m.add_function(wrap_pyfunction!(recover_flowers, m)?)
}
