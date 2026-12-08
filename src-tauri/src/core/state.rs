use std::sync::Arc;

use sqlx::SqlitePool;
use tokio::sync::RwLock;

use crate::config::AppConfig;
use crate::industry::HttpTransport;
use crate::security::SecretStore;
use crate::storage::AppPaths;

/// Shared state managed by Tauri. Cheap to clone pieces out of; no locks held across await on the pool.
pub struct AppState {
    pub paths: AppPaths,
    pub db: SqlitePool,
    pub config: RwLock<AppConfig>,
    pub secrets: Arc<dyn SecretStore>,
    /// Shared HTTPS connection pool + rate limiter for Industry.
    pub http: Arc<HttpTransport>,
    /// Telegram login/session (Phase 03).
    pub telegram: Arc<crate::telegram::TelegramService>,
    /// Chat monitoring (Phase 04).
    pub monitor: Arc<crate::telegram::MediaMonitor>,
    /// Persistent job queue (Phase 05).
    pub jobs: Arc<crate::jobs::JobEngine>,
    pub started_at: std::time::Instant,
}
