//! Lightweight queue refresh on the same cycle as Telegram like checks. Feature extraction stays
//! in the existing serial artwork job, so a long scan never delays fetching new orders.
use std::path::PathBuf;
use std::sync::Arc;

use sqlx::SqlitePool;

use crate::core::{AppError, AppResult};
use crate::industry::{session, HttpIndustryClient, HttpTransport, IndustryError};
use crate::jobs::JobEngine;
use crate::security::SecretStore;

pub struct QueueRefresh {
    pub db: SqlitePool,
    pub config_file: PathBuf,
    pub secrets: Arc<dyn SecretStore>,
    pub http: Arc<HttpTransport>,
    pub jobs: Arc<JobEngine>,
}

impl QueueRefresh {
    pub async fn run_once(&self) -> AppResult<()> {
        let config_file = self.config_file.clone();
        let secrets = self.secrets.clone();
        let _pipeline = super::automation::PIPELINE.lock().await;
        // OS keychain access must not block Telegram's asynchronous network work.
        let configured = tokio::task::spawn_blocking(move || {
            let config = crate::config::store::load_or_init(&config_file)?;
            let Some(base) = config.industry_base_url else {
                return AppResult::Ok(None);
            };
            match session::token_for(secrets.as_ref(), &base) {
                Ok(token) => Ok(Some((base, token))),
                Err(AppError::Industry(
                    IndustryError::NotLoggedIn | IndustryError::Unauthorized,
                )) => Ok(None),
                Err(error) => Err(error),
            }
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;
        let Some((base, token)) = configured else {
            return Ok(());
        };
        let client = HttpIndustryClient::new(self.http.clone(), &base)?;
        if let Err(error) = super::sync::refresh_queue(&self.db, &client, &token).await {
            if let AppError::Industry(ref api_error) = error {
                session::on_api_error(self.secrets.as_ref(), api_error);
            }
            return Err(error);
        }
        // One pending pass is enough even when the current scan is still working.
        super::sync::request_follow_up_sync(&self.db).await?;
        self.jobs.wake();
        Ok(())
    }
}
