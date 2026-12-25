mod grid;
mod placement;
mod plan;
use plan::PyTarget;

use petit_flower::grid::{Point, Shape};
use std::collections::{HashMap, HashSet};

use petit_flower::{INVALID_LAYOUT, Inventory};
use pyo3::{
    exceptions::PyException,
    prelude::*,
    types::{IntoPyDict, PyDict, PyInt, PyList},
};

pyo3::create_exception!(_native, PlacementError, PyException);

fn dimension(value: &Bound<'_, PyAny>) -> PyResult<usize> {
    if !value.is_exact_instance_of::<PyInt>() {
        return Err(PlacementError::new_err(INVALID_LAYOUT));
    }
    value
        .extract()
        .map_err(|_| PlacementError::new_err(INVALID_LAYOUT))
}

#[pyfunction]
fn flower_targets(
    rows: &Bound<'_, PyAny>,
    cols: &Bound<'_, PyAny>,
    cells: &Bound<'_, PyAny>,
    obstacles: &Bound<'_, PyAny>,
    names: Vec<String>,
) -> PyResult<Vec<PyTarget>> {
    let rows = dimension(rows)?;
    let cols = dimension(cols)?;
    let cells = cells
        .cast::<PyList>()
        .map_err(|_| PlacementError::new_err(INVALID_LAYOUT))?
        .extract()
        .map_err(|_| PlacementError::new_err(INVALID_LAYOUT))?;
    let mask = obstacles
        .cast::<PyList>()
        .map(|items| {
            items
                .iter()
                .map(|v| v.is_truthy())
                .collect::<PyResult<Vec<_>>>()
        })
        .ok()
        .transpose()?;
    let targets = petit_flower::targets(
        rows,
        cols,
        cells,
        &HashSet::from_iter(names),
        mask.as_deref(),
    )
    .map_err(PlacementError::new_err)?;
    Ok(targets.into_iter().map(PyTarget).collect())
}

#[pyfunction]
fn flower_inventory<'py>(
    stacks: &Bound<'py, PyAny>,
    required: Vec<(String, u64)>,
) -> PyResult<Bound<'py, PyDict>> {
    let mut inventory = Inventory::default();
    for item in stacks.try_iter()? {
        let (name, bud, count) = item?.extract()?;
        inventory
            .observe(name, bud, count)
            .map_err(PlacementError::new_err)?;
    }
    inventory
        .totals(&required)
        .map_err(PlacementError::new_err)?
        .into_py_dict(stacks.py())
}

#[pyfunction]
fn corner_indices(rows: usize, cols: usize) -> PyResult<Vec<usize>> {
    Ok(Shape::new(rows, cols)
        .map_err(PlacementError::new_err)?
        .corners()
        .collect())
}

#[pyfunction]
fn align_to_corners(
    mut points: Vec<Point>,
    rows: usize,
    cols: usize,
    measured: HashMap<usize, Point>,
) -> PyResult<Vec<Point>> {
    Shape::new(rows, cols)
        .and_then(|shape| shape.align(&mut points, &measured))
        .map_err(PlacementError::new_err)?;
    Ok(points)
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    grid::register(m)?;
    plan::register(m)?;
    placement::register(m)?;
    m.add_function(wrap_pyfunction!(corner_indices, m)?)?;
    m.add_function(wrap_pyfunction!(align_to_corners, m)?)?;
    m.add("PlacementError", m.py().get_type::<PlacementError>())?;
    m.add_function(wrap_pyfunction!(flower_targets, m)?)?;
    m.add_function(wrap_pyfunction!(flower_inventory, m)?)
}
