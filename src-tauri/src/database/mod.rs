use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use serde::Serialize;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;

use crate::core::{AppError, AppResult};

/// Versioned migrations embedded at compile time from `src-tauri/migrations`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Open (creating if needed) the local SQLite database with WAL, foreign keys and a busy timeout,
/// then apply pending migrations.
pub async fn open(path: &Path) -> AppResult<SqlitePool> {
    let url = format!("sqlite://{}", path.display());
    let options = SqliteConnectOptions::from_str(&url)
        .map_err(|e| AppError::Internal(format!("invalid sqlite path: {e}")))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await?;

    MIGRATOR.run(&pool).await?;
    Ok(pool)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseStatus {
    pub ok: bool,
    pub journal_mode: String,
    pub foreign_keys: bool,
    pub schema_version: Option<i64>,
    pub migrations_applied: i64,
    pub migrations_known: usize,
}

pub async fn status(pool: &SqlitePool) -> AppResult<DatabaseStatus> {
    let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(pool)
        .await?;
    let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(pool)
        .await?;
    let (applied, latest): (i64, Option<i64>) =
        sqlx::query_as("SELECT COUNT(*), MAX(version) FROM _sqlx_migrations WHERE success = 1")
            .fetch_one(pool)
            .await?;
    Ok(DatabaseStatus {
        ok: true,
        journal_mode,
        foreign_keys: foreign_keys == 1,
        schema_version: latest,
        migrations_applied: applied,
        migrations_known: MIGRATOR.iter().count(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn open_applies_migrations_and_pragmas() {
        let dir = tempfile::tempdir().unwrap();
        let pool = open(&dir.path().join("t.sqlite")).await.unwrap();
        let s = status(&pool).await.unwrap();
        assert_eq!(s.journal_mode.to_lowercase(), "wal");
        assert!(s.foreign_keys);
        assert_eq!(s.migrations_applied as usize, s.migrations_known);
        assert!(s.schema_version.is_some());
    }

    #[tokio::test]
    async fn two_frame_migration_clears_video_evidence_but_preserves_photo_and_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir.path().join("frames.sqlite")).await.unwrap();
        sqlx::query(
            "INSERT INTO telegram_chats(account_id,chat_id,kind,title) VALUES(1,2,'group','test')",
        )
        .execute(&db)
        .await
        .unwrap();
        for (id, kind, mime, n) in [
            ("v", "video", "video/mp4", 1),
            ("p", "photo", "image/jpeg", 2),
        ] {
            sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,media_type,mime_type) VALUES(?,1,2,?,'2026-12-09',?,?)").bind(id).bind(n).bind(kind).bind(mime).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO media_texts(media_id,text) VALUES(?,'name')")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO media_embeddings(media_id,model_version,vectors,frame_count) VALUES(?,'model',X'00',6)").bind(id).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO artwork_pair_scores VALUES('art',?,'model',50,50,0.3)")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO artwork_identity_rechecks VALUES('art',?,'model','reader','digest','[]')").bind(id).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO artwork_confirmations(media_id,sub_barcode,model_version) VALUES(?,'chosen','model')").bind(id).execute(&db).await.unwrap();
        }
        sqlx::raw_sql(include_str!(
            "../../migrations/20261209000024_two_video_frames.sql"
        ))
        .execute(&db)
        .await
        .unwrap();
        for sql in [
            "SELECT media_id FROM media_texts",
            "SELECT media_id FROM media_embeddings",
            "SELECT media_id FROM artwork_pair_scores",
            "SELECT media_id FROM artwork_identity_rechecks",
        ] {
            let ids: Vec<String> = sqlx::query_scalar(sql).fetch_all(&db).await.unwrap();
            assert_eq!(ids, ["p"]);
        }
        let choices: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artwork_confirmations")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(choices, 2);
    }

    #[tokio::test]
    async fn reopening_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sqlite");
        open(&path).await.unwrap().close().await;
        let pool = open(&path).await.unwrap();
        assert!(status(&pool).await.unwrap().ok);
    }
}
