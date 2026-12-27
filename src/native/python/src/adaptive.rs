use petit_game::CastWater;
use pyo3::{buffer::PyBuffer, prelude::*};
use std::sync::atomic::{AtomicU8, Ordering};

type Point = (f64, f64);

fn water_map<'a>(
    py: Python<'_>,
    buf: &'a PyBuffer<u8>,
) -> PyResult<Option<CastWater<impl Fn(usize, usize) -> bool + 'a>>> {
    let (&[height, width], &[row, col]) = (buf.shape(), buf.strides()) else {
        return Ok(None);
    };
    let base = buf.buf_ptr().cast::<u8>();
    // AtomicU8::from_ptr requires writable memory. Keep unusual exports
    // (read-only files and indirect buffers) on PyO3's copy path.
    let copy = (buf.readonly() || buf.suboffsets().is_some())
        .then(|| buf.to_vec(py))
        .transpose()?;
    Ok(CastWater::new(width, height, move |x, y| {
        if let Some(pixels) = &copy {
            return pixels[y * width + x] != 0;
        }
        let p = base
            .wrapping_offset(row.wrapping_mul(y as isize))
            .wrapping_offset(col.wrapping_mul(x as isize));
        // SAFETY: CastWater only visits in-bounds coordinates. The live buffer
        // export pins each addressed byte, even on a reversed view. Read a
        // single aligned byte atomically, never borrow the entire NumPy array.
        unsafe { AtomicU8::from_ptr(p).load(Ordering::Relaxed) != 0 }
    }))
}

#[pyfunction]
fn bank_offset(
    py: Python<'_>,
    water: PyBuffer<u8>,
    x: f64,
    y: f64,
) -> PyResult<Option<(i32, i32)>> {
    Ok(water_map(py, &water)?
        .and_then(|mask| mask.bank_offset([x, y]))
        .map(Into::into))
}

#[pyfunction]
fn safe_lead(py: Python<'_>, water: PyBuffer<u8>, x: f64, y: f64, ahead: Point) -> PyResult<Point> {
    Ok(water_map(py, &water)?
        .map(|mask| mask.safe_lead([x, y], ahead.into()).into())
        .unwrap_or_default())
}

#[pyclass(name = "SwimTrack", module = "maapetit._native")]
struct Swim(petit_game::SwimTrack);

#[pymethods]
impl Swim {
    #[new]
    fn new() -> Self {
        Self(Default::default())
    }
    #[getter]
    fn velocity(&self) -> Point {
        self.0.velocity().into()
    }
    #[getter]
    fn ahead(&self) -> Point {
        self.0.ahead().into()
    }
    #[getter]
    fn samples(&self) -> u32 {
        self.0.samples()
    }
    fn reset(&mut self) {
        self.0.reset()
    }
    #[pyo3(signature = (dx, dy, dt, *, latency, inferred))]
    fn update(&mut self, dx: f64, dy: f64, dt: f64, latency: f64, inferred: bool) {
        use petit_game::SwimSource;
        let source = if inferred {
            SwimSource::Mouse
        } else {
            SwimSource::Background
        };
        self.0.update([dx, dy], dt, latency, source);
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Swim>()?;
    m.add_function(wrap_pyfunction!(bank_offset, m)?)?;
    m.add_function(wrap_pyfunction!(safe_lead, m)?)
}
