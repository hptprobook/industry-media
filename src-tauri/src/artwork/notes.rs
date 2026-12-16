//! Notes the user leaves on an order or a file, kept with what the app knew at that moment, so that
//! a wrong match can be looked into later. One readable file plus copies of the pictures, outside
//! everything the cleanup and a model switch delete.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use sqlx::SqlitePool;

use crate::artwork::sync;
use crate::core::{AppError, AppResult};

/// Verdicts written for one file: the matches first, then the candidates refused by the picture
/// check, then the rest.
const MAX_VERDICTS: i64 = 8;

pub struct Places<'a> {
    pub data: &'a Path,
    pub cache: &'a Path,
    pub media: &'a Path,
}

/// Appends one entry and returns the file written to.
pub async fn add(
    db: &SqlitePool,
    places: Places<'_>,
    sub_barcode: Option<&str>,
    media_ids: &[String],
    note: &str,
) -> AppResult<PathBuf> {
    let folder = places.data.join("training");
    let pictures = folder.join("pictures");
    tokio::fs::create_dir_all(&pictures).await?;

    let (now, model): (String, Option<String>) = sqlx::query_as(
        "SELECT strftime('%Y-%m-%d %H:%M:%S', 'now', 'localtime'),
            (SELECT model FROM ai_state WHERE id = 1)",
    )
    .fetch_one(db)
    .await?;
    let mut entry = format!("\n## {now}\n\n**Ghi chú:**\n\n");
    for line in note.lines() {
        let _ = writeln!(entry, "> {line}");
    }
    let _ = writeln!(entry, "\n- Model: {}", model.as_deref().unwrap_or("-"));

    if let Some(sub) = sub_barcode {
        let code: Option<String> =
            sqlx::query_scalar("SELECT pw_order_id FROM artwork_orders WHERE sub_barcode = ?")
                .bind(sub)
                .fetch_optional(db)
                .await?
                .flatten();
        let _ = writeln!(
            entry,
            "- Đơn: {} (sub_barcode {sub})",
            code.as_deref().unwrap_or("không mã")
        );
        let artworks: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT f.sha256 FROM artwork_refs r
             JOIN artwork_files f ON f.url = r.url
             WHERE r.sub_barcode = ? AND f.sha256 IS NOT NULL",
        )
        .bind(sub)
        .fetch_all(db)
        .await?;
        for sha in artworks {
            let copy = pictures.join(format!("art-{sha}.jpg"));
            keep(&sync::full_artwork_path(places.cache, &sha), &copy).await;
            let _ = writeln!(entry, "- Artwork {}", copy.display());
            reading(db, &mut entry, &format!("art:{sha}"), model.as_deref()).await?;
        }
    }

    for id in media_ids {
        let file: Option<(Option<String>, String)> =
            sqlx::query_as("SELECT local_file_path, mime_type FROM telegram_media WHERE id = ?")
                .bind(id)
                .fetch_optional(db)
                .await?;
        let Some((path, mime)) = file else {
            return Err(AppError::NotFound("media".into()));
        };
        // The id names a row, so it is safe as part of a file name.
        let copy = pictures.join(format!("media-{id}.jpg"));
        keep(&sync::media_thumb_path(places.cache, id), &copy).await;
        let _ = writeln!(entry, "\n### Media {id} ({mime})\n");
        let _ = writeln!(entry, "- Ảnh giữ lại: {}", copy.display());
        if let Some(path) = path {
            let _ = writeln!(entry, "- File gốc: {}", places.media.join(path).display());
        }
        let given: Option<(Option<String>, String)> = sqlx::query_as(
            "SELECT sub_barcode, assignment_source FROM artwork_confirmations WHERE media_id = ?",
        )
        .bind(id)
        .fetch_optional(db)
        .await?;
        if let Some((Some(sub), source)) = given {
            let _ = writeln!(entry, "- Đang gán: {sub} ({source})");
        }
        reading(db, &mut entry, &format!("media:{id}"), model.as_deref()).await?;
        let verdicts: Vec<(String, String, bool, f64, String)> = sqlx::query_as(
            "SELECT r.sub_barcode, p.sha256, p.matched, p.confidence, p.reason
             FROM ai_pairs p
             JOIN artwork_files f ON f.sha256 = p.sha256
             JOIN artwork_refs r ON r.url = f.url
             WHERE p.media_id = ?1 AND p.model = ?2 AND (?3 IS NULL OR r.sub_barcode = ?3)
             GROUP BY r.sub_barcode, p.sha256
             ORDER BY p.matched DESC, (p.reason LIKE '%ác nhận hình%') DESC, p.confidence DESC
             LIMIT ?4",
        )
        .bind(id)
        .bind(model.as_deref())
        .bind(sub_barcode)
        .bind(MAX_VERDICTS)
        .fetch_all(db)
        .await?;
        for (sub, sha, matched, confidence, reason) in verdicts {
            let verdict = if matched { "KHỚP" } else { "không khớp" };
            let _ = writeln!(
                entry,
                "- AI: {verdict} {confidence:.2} với {sub} (art {sha}): {reason}"
            );
        }
    }

    let file = folder.join("notes.md");
    let mut text = match tokio::fs::read_to_string(&file).await {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            "# Ghi chú training\n".to_string()
        }
        Err(error) => return Err(error.into()),
    };
    text.push_str(&entry);
    tokio::fs::write(&file, text).await?;
    Ok(file)
}

/// A missing picture is not worth losing the note over.
async fn keep(from: &Path, to: &Path) {
    if tokio::fs::copy(from, to).await.is_err() {
        tracing::warn!("training picture not copied");
    }
}

async fn reading(
    db: &SqlitePool,
    entry: &mut String,
    key: &str,
    model: Option<&str>,
) -> AppResult<()> {
    let text: Option<String> =
        sqlx::query_scalar("SELECT text FROM ai_reads WHERE key = ? AND model = ?")
            .bind(key)
            .bind(model)
            .fetch_optional(db)
            .await?;
    if let Some(text) = text {
        let _ = writeln!(entry, "  - AI đọc: {}", text.replace('\n', " | "));
    }
    let profile: Option<String> =
        sqlx::query_scalar("SELECT profile FROM ai_profiles WHERE key = ? AND model = ?")
            .bind(key)
            .bind(model)
            .fetch_optional(db)
            .await?;
    if let Some(profile) = profile {
        let _ = writeln!(entry, "  - Mô tả AI (JSON): `{profile}`");
    }
    Ok(())
}
