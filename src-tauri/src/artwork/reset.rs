//! The two buttons that throw AI work away: clearing what is no longer used, and reading every
//! artwork again. Neither touches orders, chosen files or uploads.

use std::collections::HashSet;
use std::path::Path;

use serde::Serialize;
use sqlx::SqlitePool;

use crate::core::AppResult;

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Cleaned {
    pub answers: u64,
    pub files: u64,
}

/// Saved answers that nothing can use: of another model, or about a picture that is gone.
const STALE: [&str; 5] = [
    "DELETE FROM ai_pairs WHERE model <> (SELECT model FROM ai_state WHERE id = 1)",
    "DELETE FROM ai_reads WHERE model <> (SELECT model FROM ai_state WHERE id = 1)",
    "DELETE FROM ai_pairs WHERE media_id NOT IN (SELECT id FROM telegram_media)
        OR sha256 NOT IN (SELECT f.sha256 FROM artwork_files f
            JOIN artwork_refs r ON r.url = f.url WHERE f.sha256 IS NOT NULL)",
    "DELETE FROM ai_reads WHERE (key LIKE 'media:%'
            AND substr(key, 7) NOT IN (SELECT id FROM telegram_media))
        OR (key LIKE 'art:%' AND substr(key, 5) NOT IN (SELECT f.sha256 FROM artwork_files f
            JOIN artwork_refs r ON r.url = f.url WHERE f.sha256 IS NOT NULL))",
    "DELETE FROM artwork_files WHERE url NOT IN (SELECT url FROM artwork_refs)",
];

/// Drops stale answers, then the cached pictures that belong to no artwork or media any more.
/// The caller holds the pipeline, so nothing is being downloaded or asked.
pub async fn clean(db: &SqlitePool, cache: &Path) -> AppResult<Cleaned> {
    let mut cleaned = Cleaned::default();
    let mut tx = db.begin().await?;
    for statement in STALE {
        cleaned.answers += sqlx::query(statement)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    }
    tx.commit().await?;

    let mut keep = HashSet::new();
    let shas: Vec<String> =
        sqlx::query_scalar("SELECT sha256 FROM artwork_files WHERE sha256 IS NOT NULL")
            .fetch_all(db)
            .await?;
    for sha in shas {
        keep.insert(crate::artwork::sync::thumb_path(cache, &sha));
        keep.insert(crate::artwork::sync::full_artwork_path(cache, &sha));
    }
    let media: Vec<String> = sqlx::query_scalar("SELECT id FROM telegram_media")
        .fetch_all(db)
        .await?;
    keep.extend(
        media
            .iter()
            .map(|id| crate::artwork::sync::media_thumb_path(cache, id)),
    );
    // Left by the matcher that ran on this machine before the AI one.
    let _ = tokio::fs::remove_dir_all(cache.join("detail")).await;
    let Ok(mut entries) = tokio::fs::read_dir(cache).await else {
        return Ok(cleaned);
    };
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "jpg")
            && !keep.contains(&path)
            && tokio::fs::remove_file(&path).await.is_ok()
        {
            cleaned.files += 1;
        }
    }
    Ok(cleaned)
}

/// Forgets the artworks and everything concluded from them, so that the next run downloads them,
/// reads them and compares every waiting media again.
pub async fn forget_artworks(db: &SqlitePool) -> AppResult<()> {
    let mut tx = db.begin().await?;
    for statement in [
        "DELETE FROM ai_pairs",
        "DELETE FROM ai_reads WHERE key LIKE 'art:%'",
        "DELETE FROM artwork_files",
    ] {
        sqlx::query(statement).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
