#[cfg(feature = "compiler")]
mod compiler;
mod kernels;
mod model;
#[cfg(any(feature = "compiler", target_os = "android"))]
mod nnapi;
#[cfg(target_os = "android")]
pub use nnapi::{AcceleratedDetector, Accelerator, DeviceTiming};
mod op;
mod session;
mod shape;
mod workers;

#[cfg(feature = "compiler")]
pub use compiler::{Calibrator, compile, compile_nnapi, inspect};
pub use kernels::Cpu;
pub use model::{LayerWork, Model};
pub use session::{Observation, Output, Session};
