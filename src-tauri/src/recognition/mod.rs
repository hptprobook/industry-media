//! Barcode recognition of downloaded images (Phase 06).
//!
//! Reads originals, never writes them. Mapping a value to an Industry order is Phase 08; nothing
//! here decides which order a picture belongs to.

pub mod engine;
pub mod handler;
pub mod parser;
pub mod store;

#[cfg(test)]
mod tests;

pub use handler::{recognition_job, RecognitionHandler};
pub use parser::{parse, Kind};
