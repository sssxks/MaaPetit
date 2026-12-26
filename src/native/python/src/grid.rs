use super::PlacementError;
use petit_flower::{Grid, Point, Shape, Vector};
use petit_hud::{DRAG_BOTTOM, DRAG_TOP, DragArea};
use pyo3::prelude::*;

#[pyclass(name = "Grid", module = "maapetit._native", frozen, eq)]
#[derive(PartialEq)]
pub(super) struct PyGrid(pub Grid);

#[pymethods]
impl PyGrid {
    #[new]
    #[pyo3(signature=(center, right, down, perspective=0.0))]
    fn new(center: Point, right: Vector, down: Vector, perspective: f64) -> Self {
        Self(Grid {
            center,
            right,
            down,
            perspective,
        })
    }

    #[getter]
    fn center(&self) -> Point {
        self.0.center
    }
    #[getter]
    fn right(&self) -> Vector {
        self.0.right
    }
    #[getter]
    fn down(&self) -> Vector {
        self.0.down
    }
    #[getter]
    fn perspective(&self) -> f64 {
        self.0.perspective
    }
    #[getter]
    fn pitch(&self) -> f64 {
        self.0.pitch()
    }

    fn point(&self, col: i32, row: i32) -> Point {
        self.0.point(col, row)
    }
}

#[pyfunction]
fn over_load_meter(point: Point) -> bool {
    petit_hud::over_load_meter(point)
}

#[pyfunction]
fn clear_of_controls(point: Point, pitch: f64) -> bool {
    petit_hud::clear_of_controls(point, pitch)
}

#[pyfunction]
fn same_tile(center: Point, point: Point, grid: &PyGrid) -> bool {
    grid.0.same_tile(center, point)
}

#[pyfunction]
fn reachable(center: Point, pointer: Point, grid: &PyGrid) -> bool {
    petit_hud::can_reach_tile(center, pointer, grid.0)
}

#[pyfunction(signature=(point, drag_top=DRAG_TOP, drag_bottom=DRAG_BOTTOM))]
fn drag_point(point: Point, drag_top: i32, drag_bottom: i32) -> Point {
    DragArea {
        top: drag_top,
        bottom: drag_bottom,
    }
    .cursor(point)
}

#[pyfunction(signature=(point, grid, drag_top=DRAG_TOP, drag_bottom=DRAG_BOTTOM))]
fn can_preview(point: Point, grid: &PyGrid, drag_top: i32, drag_bottom: i32) -> bool {
    DragArea {
        top: drag_top,
        bottom: drag_bottom,
    }
    .can_preview(point, grid.0)
}

#[pyfunction(signature=(grid, rows, cols, drag_top=DRAG_TOP, drag_bottom=DRAG_BOTTOM))]
fn layout_points(
    grid: &PyGrid,
    rows: usize,
    cols: usize,
    drag_top: i32,
    drag_bottom: i32,
) -> PyResult<Vec<Point>> {
    let shape = Shape::new(rows, cols).map_err(PlacementError::new_err)?;
    Ok(DragArea {
        top: drag_top,
        bottom: drag_bottom,
    }
    .fit(grid.0, shape))
}

#[pyfunction]
fn flower_drag_limits(size: Point, fullscreen: bool) -> (i32, i32, i32) {
    let (side, area) = petit_hud::drag_limits(size, fullscreen);
    (side, area.top, area.bottom)
}

#[pyfunction]
fn flower_pickup(center: Point, size: Point, side: i32, bottom: i32) -> PyResult<[Point; 3]> {
    petit_hud::pickup(center, size, side, bottom).map_err(PlacementError::new_err)
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(flower_pickup, m)?)?;
    m.add_function(wrap_pyfunction!(flower_drag_limits, m)?)?;
    m.add_class::<PyGrid>()?;
    m.add("DRAG_TOP", DRAG_TOP)?;
    m.add("DRAG_BOTTOM", DRAG_BOTTOM)?;
    m.add("DRAG_SIDE", petit_hud::DRAG_SIDE)?;
    m.add("HEADER_BOTTOM", petit_hud::HEADER_BOTTOM)?;
    m.add_function(wrap_pyfunction!(over_load_meter, m)?)?;
    m.add_function(wrap_pyfunction!(clear_of_controls, m)?)?;
    m.add_function(wrap_pyfunction!(same_tile, m)?)?;
    m.add_function(wrap_pyfunction!(reachable, m)?)?;
    m.add_function(wrap_pyfunction!(drag_point, m)?)?;
    m.add_function(wrap_pyfunction!(can_preview, m)?)?;
    m.add_function(wrap_pyfunction!(layout_points, m)?)
}
