use petit_hud::{BiteProbe, BiteSearch, BiteWindows};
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

#[pyfunction]
fn bite_windows(
    half: PyBuffer<u8>,
    width: usize,
    height: usize,
    icon: usize,
    peaks: &Bound<'_, PyAny>,
) -> PyResult<Vec<Rect>> {
    let invalid = || PyValueError::new_err("expected a half-size H×W×3 BGR bite crop");
    let search = BiteSearch::new(width, height, icon).ok_or_else(invalid)?;
    if half.shape() != [height / 2, width / 2, 3] {
        return Err(invalid());
    }
    let pixels = half.to_vec(peaks.py())?;
    let windows = match search.windows(&pixels).ok_or_else(invalid)? {
        BiteWindows::Direct(boxes) => boxes,
        BiteWindows::Pyramid => search.refine(peaks.call0()?.extract()?),
    };
    Ok(windows.into_iter().map(Into::into).collect())
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<BiteSchedule>()?;
    m.add("BITE_SEARCH_ROI", Rect::from(petit_hud::BITE_SEARCH_ROI))?;
    m.add(
        "BITE_SCALES",
        pyo3::types::PyTuple::new(m.py(), petit_hud::BITE_SCALES)?,
    )?;
    m.add("BITE_CC_THRESHOLD", petit_hud::BITE_CC_THRESHOLD)?;
    m.add("BITE_SQ_THRESHOLD", petit_hud::BITE_SQ_THRESHOLD)?;
    m.add_function(wrap_pyfunction!(bite_windows, m)?)
}
