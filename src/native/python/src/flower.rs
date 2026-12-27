use petit_flower::{Inventory, Point, Shape};
use std::collections::HashMap;

use pyo3::{
    exceptions::PyException,
    prelude::*,
    types::{IntoPyDict, PyDict},
};

pyo3::create_exception!(_native, PlacementError, PyException);

#[pyfunction]
fn flower_inventory<'py>(
    stacks: &Bound<'py, PyAny>,
    required: Option<Vec<(String, u64)>>,
) -> PyResult<Bound<'py, PyDict>> {
    let mut inventory = Inventory::new(required.as_deref());
    for item in stacks.try_iter()? {
        let (name, bud, count) = item?.extract()?;
        inventory
            .observe(name, bud, count)
            .map_err(PlacementError::new_err)?;
    }
    inventory
        .totals()
        .map_err(PlacementError::new_err)?
        .into_py_dict(stacks.py())
}

#[pyfunction]
fn select_flower(wanted: Vec<String>, page: Vec<(String, Option<u32>)>) -> Option<usize> {
    petit_flower::select(wanted.iter().map(String::as_str), &page)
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

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(select_flower, m)?)?;
    m.add_function(wrap_pyfunction!(corner_indices, m)?)?;
    m.add_function(wrap_pyfunction!(align_to_corners, m)?)?;
    m.add("PlacementError", m.py().get_type::<PlacementError>())?;
    m.add_function(wrap_pyfunction!(flower_inventory, m)?)
}
