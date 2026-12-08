//! Persistent local job queue (Phase 05): SQLite holds the jobs, Tokio runs them.
//!
//! Single process, no broker. The queue knows nothing about Telegram or any other domain; work is
//! provided by [`JobHandler`] implementations.

pub mod cleanup;
pub mod engine;
pub mod store;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

pub use engine::{Gate, JobEngine, JobHandler, Outcome, Progress};
pub use store::{Job, NewJob};

/// Queue categories. A category without a registered handler is never claimed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    TelegramSync,
    Download,
    Recognition,
    ArtworkIndex,
    ImageProcessing,
    VideoProcessing,
    Upload,
    Cleanup,
}

impl Category {
    pub const ALL: [Category; 8] = [
        Self::TelegramSync,
        Self::Download,
        Self::Recognition,
        Self::ArtworkIndex,
        Self::ImageProcessing,
        Self::VideoProcessing,
        Self::Upload,
        Self::Cleanup,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TelegramSync => "telegram_sync",
            Self::Download => "download",
            Self::Recognition => "recognition",
            Self::ArtworkIndex => "artwork_index",
            Self::ImageProcessing => "image_processing",
            Self::VideoProcessing => "video_processing",
            Self::Upload => "upload",
            Self::Cleanup => "cleanup",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == value)
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
