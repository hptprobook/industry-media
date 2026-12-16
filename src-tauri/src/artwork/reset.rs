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
const STALE: [&str; 6] = [
    "DELETE FROM ai_pairs WHERE model <> (SELECT model FROM ai_state WHERE id = 1)",
    "DELETE FROM ai_profiles WHERE model <> (SELECT model FROM ai_state WHERE id = 1)
        OR version <> 3
        OR (key LIKE 'media:%' AND substr(key, 7) NOT IN (SELECT id FROM telegram_media))
        OR (key LIKE 'art:%' AND substr(key, 5) NOT IN (SELECT f.sha256 FROM artwork_files f
            JOIN artwork_refs r ON r.url = f.url WHERE f.sha256 IS NOT NULL))",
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
        for side in [crate::artwork::ai::SIDE, crate::artwork::ai::LABEL_SIDE] {
            keep.insert(crate::artwork::sync::sent_artwork_path(cache, &sha, side));
        }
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
/// Answers about an artwork that no order uses any more, for example after an order's design was
/// replaced. A file matched to such an artwork is asked about again from the start, since its other
/// designs were only skipped because it had a match. Nothing is dropped while no artwork is listed,
/// so a failed queue read cannot wipe every answer.
pub async fn forget_replaced(db: &SqlitePool) -> AppResult<u64> {
    macro_rules! referenced {
        () => {
            "(SELECT f.sha256 FROM artwork_files f
              JOIN artwork_refs r ON r.url = f.url WHERE f.sha256 IS NOT NULL)"
        };
    }
    let listed: i64 = sqlx::query_scalar(concat!("SELECT COUNT(*) FROM ", referenced!()))
        .fetch_one(db)
        .await?;
    if listed == 0 {
        return Ok(0);
    }
    let mut tx = db.begin().await?;
    let mut dropped = sqlx::query(concat!(
        "DELETE FROM ai_pairs WHERE media_id IN (SELECT media_id FROM ai_pairs
             WHERE matched = 1 AND sha256 NOT IN ",
        referenced!(),
        ") AND media_id NOT IN (SELECT media_id FROM artwork_confirmations)"
    ))
    .execute(&mut *tx)
    .await?
    .rows_affected();
    dropped += sqlx::query(concat!(
        "DELETE FROM ai_pairs WHERE sha256 NOT IN ",
        referenced!()
    ))
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(dropped)
}

pub async fn forget_artworks(db: &SqlitePool) -> AppResult<()> {
    let mut tx = db.begin().await?;
    for statement in [
        "DELETE FROM ai_pairs",
        "DELETE FROM ai_reads WHERE key LIKE 'art:%'",
        "DELETE FROM ai_profiles WHERE key LIKE 'art:%'",
        "DELETE FROM artwork_files",
    ] {
        sqlx::query(statement).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
