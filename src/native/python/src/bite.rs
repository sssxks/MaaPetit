mod tools;

use petit_hud::BiteProbe;
use pyo3::{buffer::PyBuffer, exceptions::PyValueError, prelude::*};

#[pyclass]
struct BiteSchedule(BiteProbe);

type Rect = (usize, usize, usize, usize);

#[pymethods]
impl BiteSchedule {
    #[new]
    fn new() -> Self {
        Self(BiteProbe::default())
    }

    fn local(&self, center: [i32; 2]) -> Option<Rect> {
        BiteProbe::local(center).map(Into::into)
    }

    fn check_full(&mut self, sampled_at: f64, tried_local: bool) -> bool {
        self.0.check_full(sampled_at, tried_local)
    }
}

#[pyclass]
struct BiteIcons(petit_hud::BiteIcons);

fn width(frame: &PyBuffer<u8>) -> PyResult<usize> {
    match frame.shape() {
        [height, width, 3] if (1..=4096).contains(height) && (1..=4096).contains(width) => {
            Ok(*width)
        }
        _ => Err(PyValueError::new_err("expected an H×W×3 BGR image")),
    }
}

#[pymethods]
impl BiteIcons {
    #[new]
    fn new() -> Self {
        Self(Default::default())
    }

    fn add(&mut self, py: Python<'_>, full: PyBuffer<u8>, half: PyBuffer<u8>) -> PyResult<()> {
        let (w, sw) = (width(&full)?, width(&half)?);
        self.0
            .add(&full.to_vec(py)?, w, &half.to_vec(py)?, sw)
            .ok_or_else(|| PyValueError::new_err("invalid hook template"))
    }

    fn windows(
        &self,
        py: Python<'_>,
        half: PyBuffer<u8>,
        w: usize,
        h: usize,
    ) -> PyResult<Vec<Rect>> {
        let invalid = || PyValueError::new_err("expected a half-size H×W×3 BGR bite crop");
        if half.shape() != [h / 2, w / 2, 3] || w > 4096 || h > 4096 {
            return Err(invalid());
        }
        let boxes = self.0.windows(half.to_vec(py)?, w, h).ok_or_else(invalid)?;
        Ok(boxes.into_iter().map(Into::into).collect())
    }

    fn best(&self, py: Python<'_>, crop: PyBuffer<u8>) -> PyResult<Option<(f64, f64, f64, Rect)>> {
        let w = width(&crop)?;
        let pixels = crop.to_vec(py)?;
        let hit = py.detach(|| self.0.best(pixels, w));
        Ok(hit.map(|p| (p.scale, p.cc_score, p.sq_score, p.bounds.into())))
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    tools::register(m)?;
    m.add_class::<BiteSchedule>()?;
    m.add("BITE_SEARCH_ROI", Rect::from(petit_hud::BITE_SEARCH_ROI))?;
    m.add(
        "BITE_SCALES",
        pyo3::types::PyTuple::new(m.py(), petit_hud::BITE_SCALES)?,
    )?;
    m.add("BITE_CC_THRESHOLD", petit_hud::BITE_CC_THRESHOLD)?;
    m.add("BITE_SQ_THRESHOLD", petit_hud::BITE_SQ_THRESHOLD)?;
    m.add_class::<BiteIcons>()
}
