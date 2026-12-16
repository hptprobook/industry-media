//! Artwork matching (Phase 13): an AI model is asked which downloaded media show the product of
//! which waiting order. This computer recognises nothing itself; reading the order codes of
//! packaging pictures (`ocr`) is the one exception.
//!
//! The confidence of a model is not a probability: automatic upload also compares the lettering.

pub mod ai;
pub mod automation;
pub mod describe;
pub mod explain;
pub mod fetch;
pub mod frames;
pub mod matching;
pub mod notes;
pub mod personalization;
pub mod refresh;
pub mod reset;
pub mod review;
pub mod selection;
pub mod service;
pub mod store;
pub mod sync;
pub mod text_match;
pub mod waiting;

#[cfg(test)]
mod tests;
