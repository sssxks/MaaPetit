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

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(bank_offset, m)?)?;
    m.add_function(wrap_pyfunction!(safe_lead, m)?)
}
