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
