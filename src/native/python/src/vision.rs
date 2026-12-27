use super::grid::PyGrid;
use petit_flower::{Frame, Point};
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

    fn card(py: Python<'_>, tile: PyBuffer<u8>) -> PyResult<Self> {
        if tile.shape() != [80, 80, 3] {
            return Err(PyValueError::new_err("expected an 80×80×3 BGR card"));
        }
        Ok(Self {
            width: 80,
            height: 80,
            pixels: tile.to_vec(py)?,
            origin: (0, 0),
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

#[pyclass(frozen, module = "maapetit._native")]
struct FlowerAtlas(petit_flower::Atlas);

#[pymethods]
impl FlowerAtlas {
    #[new]
    fn new(py: Python<'_>, icons: PyBuffer<u8>) -> PyResult<Self> {
        if !matches!(icons.shape(), [_, 32, 32, 3]) {
            return Err(PyValueError::new_err("expected N×32×32×3 flower icons"));
        }
        petit_flower::Atlas::new(&icons.to_vec(py)?)
            .map(Self)
            .map_err(PyValueError::new_err)
    }

    fn __len__(&self) -> usize {
        self.0.icon_count()
    }

    fn identify(&self, py: Python<'_>, tile: PyBuffer<u8>) -> PyResult<Option<usize>> {
        let image = Patch::card(py, tile)?;
        Ok(py.detach(|| self.0.identify(&image)))
    }
}

#[pyclass(frozen, module = "maapetit._native")]
struct FlowerDigits(petit_flower::Digits);

#[pymethods]
impl FlowerDigits {
    #[new]
    fn new(py: Python<'_>, digits: PyBuffer<u8>, labels: PyBuffer<i32>) -> PyResult<Self> {
        if !matches!(digits.shape(), [_, 12, 8]) || labels.dimensions() != 1 {
            return Err(PyValueError::new_err(
                "expected N×12×8 digit masks and N labels",
            ));
        }
        let labels = labels
            .to_vec(py)?
            .into_iter()
            .map(u8::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        petit_flower::Digits::new(&digits.to_vec(py)?, &labels)
            .map(Self)
            .map_err(PyValueError::new_err)
    }

    fn count(&self, py: Python<'_>, tile: PyBuffer<u8>) -> PyResult<Option<u32>> {
        Ok(self.0.count(&Patch::card(py, tile)?))
    }
}

#[pyfunction(signature=(frame, expected, grid, *, blocked=false))]
fn preview_center(
    frame: &Bound<'_, PyAny>,
    expected: Point,
    grid: &PyGrid,
    blocked: bool,
) -> PyResult<Option<Point>> {
    let Some(radius) = petit_flower::preview_radius(grid.0) else {
        return Ok(None);
    };
    let image = Patch::read(frame, expected, radius)?;
    let mut local = grid.0;
    local.center = image.local(grid.0.center);
    let hud = petit_hud::occlusion(expected, grid.0.center);
    let result = petit_flower::preview_center(&image, image.local(expected), local, blocked, hud);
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
    Ok(petit_flower::drop_visible(
        &first,
        &last,
        first.local(center),
    ))
}

#[pyfunction]
fn flower_card_boxes(
    frame: &Bound<'_, PyAny>,
    sx: f64,
    sy: f64,
    highlighted: bool,
) -> PyResult<Vec<(usize, usize, usize, usize)>> {
    let py = frame.py();
    let area = frame.get_item(PySlice::new(py, petit_hud::DOCK_TOP as isize, 720, 1))?;
    let buffer = PyBuffer::<u8>::get(&area)?;
    let &[height, width, 3] = buffer.shape() else {
        return Err(PyValueError::new_err("expected an H×W×3 BGR frame"));
    };
    let dock = Patch {
        width,
        height,
        pixels: buffer.to_vec(py)?,
        origin: (0, 0),
    };
    Ok(petit_hud::inventory_boxes(&dock, sx, sy, highlighted)
        .into_iter()
        .map(|b| (b.x, b.y, b.width, b.height))
        .collect())
}

#[pyfunction]
fn near_beacon(frame: &Bound<'_, PyAny>, x: f64, y: f64) -> PyResult<bool> {
    let center = (x.round_ties_even() as i32, y.round_ties_even() as i32);
    let crop = Patch::read(frame, center, petit_hud::BEACON_RADIUS)?;
    let (left, top) = crop.origin;
    Ok(petit_hud::near_beacon(
        crop.pixels.as_chunks::<3>().0,
        crop.width,
        [x - f64::from(left), y - f64::from(top)],
    ))
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(near_beacon, m)?)?;
    m.add_function(wrap_pyfunction!(flower_card_boxes, m)?)?;
    m.add_class::<FlowerAtlas>()?;
    m.add_class::<FlowerDigits>()?;
    m.add("BOTTOM_SHADE_Y", petit_hud::BOTTOM_SHADE_Y)?;
    m.add_function(wrap_pyfunction!(preview_center, m)?)?;
    m.add_function(wrap_pyfunction!(drop_visible, m)?)
}
