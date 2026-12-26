#[cfg(feature = "compiler")]
mod compiler;
mod model;
mod op;
mod shape;

#[cfg(feature = "compiler")]
pub use compiler::inspect;
pub use model::Model;
