use super::{Rect, width};
use pyo3::{buffer::PyBuffer, exceptions::PyValueError, prelude::*};

#[pyclass]
struct ToolTab(petit_hud::ToolTab);

#[pymethods]
impl ToolTab {
    #[new]
    fn new(
        py: Python<'_>,
        full: PyBuffer<u8>,
        small: PyBuffer<u8>,
        large: PyBuffer<u8>,
    ) -> PyResult<Self> {
        let w = width(&full)?;
        let invalid = || PyValueError::new_err("invalid tool badge");
        if width(&small)? != w || width(&large)? != w {
            return Err(invalid());
        }
        petit_hud::ToolTab::new(&full.to_vec(py)?, w, &small.to_vec(py)?, &large.to_vec(py)?)
            .map(Self)
            .ok_or_else(invalid)
    }

    fn scores(
        &self,
        py: Python<'_>,
        crop: PyBuffer<u8>,
        rows: usize,
        key_rows: usize,
    ) -> PyResult<(f64, f64)> {
        let w = width(&crop)?;
        let pixels = crop.to_vec(py)?;
        Ok(py.detach(|| self.0.scores(pixels, w, rows, key_rows)))
    }
}

#[pyclass]
struct RodGlyphs(petit_hud::RodGlyphs);

#[pymethods]
impl RodGlyphs {
    #[new]
    fn new() -> Self {
        Self(Default::default())
    }

    fn add(&mut self, py: Python<'_>, glyph: PyBuffer<u8>) -> PyResult<()> {
        let [h, w] = glyph.shape() else {
            return Err(PyValueError::new_err("expected an H×W gray glyph"));
        };
        if *w > 64 || *h > 64 {
            return Err(PyValueError::new_err("oversized rod glyph"));
        }
        self.0
            .add(&glyph.to_vec(py)?, *w)
            .ok_or_else(|| PyValueError::new_err("invalid rod glyph"))
    }

    fn score(&self, py: Python<'_>, crop: PyBuffer<u8>, min_brightness: u8) -> PyResult<f64> {
        let w = width(&crop)?;
        let pixels = crop.to_vec(py)?;
        Ok(py.detach(|| self.0.score(&pixels, w, min_brightness)))
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<ToolTab>()?;
    m.add_class::<RodGlyphs>()?;
    m.add("TOOL_TAB_ROI", Rect::from(petit_hud::TOOL_TAB_ROI))?;
    m.add("TOOL_TAB_BOTTOM", petit_hud::TOOL_TAB_BOTTOM)?;
    m.add("TOOL_TAB_CC_THRESHOLD", petit_hud::TOOL_TAB_CC_THRESHOLD)?;
    m.add("TOOL_TAB_SQ_THRESHOLD", petit_hud::TOOL_TAB_SQ_THRESHOLD)?;
    m.add("ROD_ACTION_ROI", Rect::from(petit_hud::ROD_ACTION_ROI))?;
    m.add(
        "ROD_ACTION_ACTIVE_ROI",
        Rect::from(petit_hud::ROD_ACTION_ACTIVE_ROI),
    )?;
    m.add(
        "ROD_ACTION_SCALES",
        pyo3::types::PyTuple::new(m.py(), petit_hud::ROD_ACTION_SCALES)?,
    )?;
    m.add(
        "ROD_ACTION_CC_THRESHOLD",
        petit_hud::ROD_ACTION_CC_THRESHOLD,
    )?;
    m.add("DIM_ROD_MIN_BRIGHTNESS", petit_hud::DIM_ROD_MIN_BRIGHTNESS)?;
    m.add("DIM_ROD_CC_THRESHOLD", petit_hud::DIM_ROD_CC_THRESHOLD)?;
    m.add(
        "ASSIST_DIM_ROD_BITE_CC_THRESHOLD",
        petit_hud::ASSIST_DIM_ROD_BITE_CC_THRESHOLD,
    )?;
    m.add(
        "ASSIST_DIM_ROD_BITE_SQ_THRESHOLD",
        petit_hud::ASSIST_DIM_ROD_BITE_SQ_THRESHOLD,
    )?;
    Ok(())
}
