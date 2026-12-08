//! Industry integration (Phase 02): HTTPS client, typed DTOs/errors, token session.
//!
//! Only endpoints that exist in Industry source are called (`docs/INDUSTRY_API_CONTRACT.md` §A).
//! No direct database access, no browser automation, no credential scraping.

pub mod client;
pub mod dto;
pub mod error;
pub mod http;
pub mod mock;
pub mod session;
pub mod token;

#[cfg(test)]
mod http_tests;

pub use client::IndustryClient;
pub use error::{IndustryError, IndustryResult};
pub use http::{HttpIndustryClient, HttpTransport};
