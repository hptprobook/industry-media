//! Tauri command handlers. Each command: typed input/output, validation, `AppError` mapping.
//! Access is restricted by the capability files in `src-tauri/capabilities/`.

pub mod ai;
pub mod albums;
pub mod artwork;
pub mod config;
pub mod industry;
pub mod jobs;
pub mod library;
pub mod packaging;
pub mod supplement;
pub mod system;
pub mod telegram;
pub mod telegram_media;
pub mod upload;

pub use ai::*;
pub use albums::*;
pub use artwork::*;
pub use config::*;
pub use industry::*;
pub use jobs::*;
pub use library::*;
pub use packaging::*;
pub use supplement::*;
pub use system::*;
pub use telegram::*;
pub use telegram_media::*;
pub use upload::*;
