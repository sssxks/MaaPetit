//! ONNX Runtime host for the bundled fishing models. Callers select the
//! runtime library and provide a 1280×720 BGRA view.
mod inland;
mod model;

pub use model::{FishDetector, Reticle, Segmenter};
