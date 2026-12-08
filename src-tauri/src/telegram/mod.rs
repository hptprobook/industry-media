//! Telegram authentication & session (Phase 03), chat monitoring and media download (Phase 04).
//!
//! Only groups/channels the user explicitly selected are read.

pub mod backend;
pub mod crypto;
pub mod download;
pub mod error;
pub mod grammers_backend;
pub mod library;
pub mod like;
pub mod liked_cleanup;
pub mod media_policy;
pub mod monitor;
pub mod service;
pub mod session;
pub mod store;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod monitor_tests;
#[cfg(test)]
mod service_tests;

pub use download::DownloadHandler;
pub use error::{TelegramError, TelegramResult};
pub use grammers_backend::GrammersFactory;
pub use monitor::MediaMonitor;
pub use service::{TelegramService, TelegramState, TelegramStatus};
