use super::grid::PyGrid;
use petit_desktop::flower;
use petit_flower::{
    grid::Point,
    vision::{self, Frame},
};
use pyo3::{buffer::PyBuffer, exceptions::PyValueError, prelude::*, types::PySlice};

struct Patch {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    origin: Point,
}

impl Patch {
    // Copy only the probed patch, including when the NumPy view has row padding.
    // No borrowed pixel data survives a Python call.
    fn read(frame: &Bound<'_, PyAny>, (x, y): Point, radius: i32) -> PyResult<Self> {
        let py = frame.py();
        let axis = |a: i32| {
            PySlice::new(
                py,
                a.saturating_sub(radius).max(0) as isize,
                a.saturating_add(radius).saturating_add(1).max(0) as isize,
                1,
            )
        };
        let area = frame.get_item((axis(y), axis(x)))?;
        let buffer = PyBuffer::<u8>::get(&area)?;
        let &[height, width, 3] = buffer.shape() else {
            return Err(PyValueError::new_err("expected an H×W×3 BGR frame"));
        };
        Ok(Self {
            width,
            height,
            pixels: buffer.to_vec(py)?,
            origin: (
                x.saturating_sub(radius).max(0),
                y.saturating_sub(radius).max(0),
            ),
        })
    }

    fn local(&self, p: Point) -> Point {
        (
            p.0.saturating_sub(self.origin.0),
            p.1.saturating_sub(self.origin.1),
        )
    }
}

impl Frame for Patch {
    fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }
    fn bgr(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 3;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]]
    }
}

#[pyfunction(signature=(frame, expected, grid, *, blocked=false))]
fn preview_center(
    frame: &Bound<'_, PyAny>,
    expected: Point,
    grid: &PyGrid,
    blocked: bool,
) -> PyResult<Option<Point>> {
    let Some(radius) = vision::preview_radius(grid.0) else {
        return Ok(None);
    };
    let image = Patch::read(frame, expected, radius)?;
    let mut local = grid.0;
    local.center = image.local(grid.0.center);
    let hud = flower::occlusion(expected, grid.0.center);
    let result = vision::preview_center(&image, image.local(expected), local, blocked, hud);
    Ok(result.map(|(x, y)| (x + image.origin.0, y + image.origin.1)))
}

#[pyfunction]
fn drop_visible(
    before: &Bound<'_, PyAny>,
    after: &Bound<'_, PyAny>,
    center: Point,
) -> PyResult<bool> {
    let first = Patch::read(before, center, 16)?;
    let last = Patch::read(after, center, 16)?;
    Ok(vision::drop_visible(&first, &last, first.local(center)))
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("BOTTOM_SHADE_Y", flower::BOTTOM_SHADE_Y)?;
    m.add_function(wrap_pyfunction!(preview_center, m)?)?;
    m.add_function(wrap_pyfunction!(drop_visible, m)?)
}
