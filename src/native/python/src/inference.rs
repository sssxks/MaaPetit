use petit_infer::{Cpu, Model, Session};
use pyo3::{buffer::PyBuffer, exceptions::PyValueError, prelude::*};

/// Each detector owns a session. Never let Python alias the reusable tensor arena.
#[pyclass(module = "maapetit._native")]
pub(crate) struct CompiledModel {
    session: Session,
}

#[pymethods]
impl CompiledModel {
    #[new]
    #[pyo3(signature = (artifact, threads=3))]
    fn new(py: Python<'_>, artifact: &[u8], threads: usize) -> PyResult<Self> {
        let session = py
            .detach(|| Session::parallel(Model::load(artifact)?, Cpu::detect(), threads))
            .map_err(|e| PyValueError::new_err(format!("invalid compiled model: {e:#}")))?;
        Ok(Self { session })
    }

    #[getter]
    fn input_shape(&self) -> Vec<usize> {
        self.session.model().input_shape().to_vec()
    }

    #[getter]
    fn output_shape(&self) -> Vec<usize> {
        self.session.model().output_shape().to_vec()
    }

    /// Return only the nonblank CTC steps. Full-width lines can otherwise
    /// copy millions of scores into Python for just a few characters.
    fn recognize(
        &mut self,
        py: Python<'_>,
        input: PyBuffer<f32>,
        classes: usize,
    ) -> PyResult<Vec<(usize, f32)>> {
        let [1, 3, 48, width] = *input.shape() else {
            return Err(PyValueError::new_err("expected a single 48px BGR line"));
        };
        self.session
            .set_text_width(width)
            .map_err(|e| PyValueError::new_err(format!("invalid OCR line: {e:#}")))?;
        let [1, _, n] = *self.session.model().output_shape() else {
            return Err(PyValueError::new_err("expected CTC scores"));
        };
        if n != classes || n == 0 {
            return Err(PyValueError::new_err("OCR keys do not match recognizer"));
        }
        input.copy_to_slice(py, self.session.input_mut())?;
        Ok(py.detach(|| ctc(self.session.run(), n)))
    }

    fn run(&mut self, py: Python<'_>, input: PyBuffer<f32>, output: PyBuffer<f32>) -> PyResult<()> {
        let model = self.session.model();
        if input.shape() != model.input_shape() || output.shape() != model.output_shape() {
            return Err(PyValueError::new_err(format!(
                "expected {:?} -> {:?}, got {:?} -> {:?}",
                model.input_shape(),
                model.output_shape(),
                input.shape(),
                output.shape()
            )));
        }
        if output.readonly() {
            return Err(PyValueError::new_err("expected writable model output"));
        }
        input.copy_to_slice(py, self.session.input_mut())?;
        let result = py.detach(|| self.session.run());
        output.copy_from_slice(py, result)
    }
}

fn ctc(scores: &[f32], classes: usize) -> Vec<(usize, f32)> {
    let mut tokens = Vec::new();
    let mut last = 0;
    for row in scores.chunks_exact(classes) {
        let mut best = 0;
        for i in 1..row.len() {
            if row[i] > row[best] {
                best = i;
            }
        }
        if best != 0 && best != last {
            tokens.push((best, row[best]));
        }
        last = best;
    }
    tokens
}

#[cfg(test)]
mod tests {
    #[test]
    fn collapse_before_thresholding_and_keep_the_first_of_tied_classes() {
        let rows = [
            [0.1, 0.5, 0.4],
            [0.0, 0.9, 0.1],
            [0.8, 0.2, 0.0],
            [0.0, 0.5, 0.5],
            [0.1, 0.0, 0.9],
        ];
        assert_eq!(
            super::ctc(rows.as_flattened(), 3),
            [(1, 0.5), (1, 0.5), (2, 0.9)]
        );
    }
}
