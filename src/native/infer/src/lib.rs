#[cfg(feature = "compiler")]
mod compiler;
mod kernels;
mod model;
mod op;
mod session;
mod shape;

#[cfg(feature = "compiler")]
pub use compiler::{compile, inspect};
pub use model::Model;
pub use session::{Observation, Session};
