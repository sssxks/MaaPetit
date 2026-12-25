use super::PlacementError;
use petit_flower::Target;
use pyo3::{
    prelude::*,
    types::{IntoPyDict, PyDict},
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

type PythonPlan<'py> = (Vec<PyTarget>, Bound<'py, PyDict>, Vec<usize>);

#[pyfunction]
fn plan_flowers<'py>(py: Python<'py>, input: &[u8]) -> PyResult<PythonPlan<'py>> {
    let plan = petit_task::flower::prepare(input).map_err(PlacementError::new_err)?;
    Ok((
        plan.targets.into_iter().map(PyTarget).collect(),
        plan.required.into_py_dict(py)?,
        plan.confirmed,
    ))
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyTarget>()?;
    m.add("MAX_PLACEMENT_SIDE", petit_task::flower::MAX_SIDE)?;
    m.add_function(wrap_pyfunction!(plan_flowers, m)?)
}
