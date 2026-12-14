//! Artwork matching (Phase 13): the text of an artwork when it has any, else local image
//! embeddings and cosine similarity.
//!
//! A similarity is a ranking value, not a probability, and never decides an order on its own.

pub mod ai;
pub mod automation;
pub mod cutout;
pub mod detail_cache;
pub mod fetch;
pub mod frames;
mod identity_recheck;
mod lighterglue;
pub mod local_features;
pub mod matching;
pub mod ocr;
pub mod personalization;
pub mod refresh;
pub mod selection;
pub mod service;
pub mod store;
pub mod sync;
pub mod text_match;

#[cfg(test)]
mod benchmark;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod miss_regression;
