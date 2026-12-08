//! Persistent local feature / pair cache. Expensive extraction and geometry run in the sync job,
//! never when a page is refreshed. Missing/invalid caches preserve the original ranking.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use super::local_features::{self, Evidence, Extractor, Features, SHORTLIST};
use super::matching::Matching;
use super::{frames, sync};

async fn model() -> Result<Arc<Extractor>, String> {
    static MODEL: tokio::sync::OnceCell<Arc<Extractor>> = tokio::sync::OnceCell::const_new();
    MODEL
        .get_or_try_init(|| async {
            tokio::task::spawn_blocking(|| Extractor::new().map(Arc::new))
                .await
                .map_err(|e| e.to_string())?
        })
        .await
        .cloned()
}

#[derive(Default, Serialize, Deserialize)]
pub struct Scores {
    pub pairs: HashMap<String, Evidence>,
}

pub fn root(cache: &Path) -> PathBuf {
    cache.join("detail").join(local_features::VERSION)
}
pub fn key(artwork: &str, media: &str) -> String {
    format!("{artwork}:{media}")
}

fn feature_path(cache: &Path, id: &str) -> PathBuf {
    let digest = format!("{:x}", Sha256::digest(id.as_bytes()));
    root(cache).join(format!("{digest}.json"))
}

async fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    if meta.len() > 32 * 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&tokio::fs::read(path).await.ok()?).ok()
}

async fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let temp = path.with_extension("tmp");
    tokio::fs::write(&temp, bytes)
        .await
        .map_err(|e| e.to_string())?;
    // Windows rename cannot replace an existing destination. A reader in this short gap simply
    // falls back to the baseline; the durable feature cache is always either valid or absent.
    if path.exists() {
        tokio::fs::remove_file(path)
            .await
            .map_err(|e| e.to_string())?;
    }
    tokio::fs::rename(temp, path)
        .await
        .map_err(|e| e.to_string())
}

pub async fn load(db: &SqlitePool) -> crate::core::AppResult<Scores> {
    let rows: Vec<(String, String, i64, i64, f64)> = sqlx::query_as(
        "SELECT s.artwork_sha,s.media_id,s.matches,s.inliers,s.coverage
         FROM artwork_pair_scores s JOIN telegram_media m ON m.id=s.media_id
         WHERE s.model_version=? AND m.download_status='completed'",
    )
    .bind(local_features::VERSION)
    .fetch_all(db)
    .await?;
    Ok(Scores {
        pairs: rows
            .into_iter()
            .map(|(sha, id, matches, inliers, coverage)| {
                (
                    key(&sha, &id),
                    Evidence {
                        matches: matches.max(0) as usize,
                        inliers: inliers.max(0) as usize,
                        coverage: coverage as f32,
                    },
                )
            })
            .collect(),
    })
}

async fn save(db: &SqlitePool, sha: &str, id: &str, evidence: Evidence) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO artwork_pair_scores
        (artwork_sha,media_id,model_version,matches,inliers,coverage)
        SELECT ?1,id,?3,?4,?5,?6 FROM telegram_media WHERE id=?2 AND download_status='completed'
        ON CONFLICT(artwork_sha,media_id,model_version) DO UPDATE SET
          matches=excluded.matches,inliers=excluded.inliers,coverage=excluded.coverage",
    )
    .bind(sha)
    .bind(id)
    .bind(local_features::VERSION)
    .bind(evidence.matches as i64)
    .bind(evidence.inliers as i64)
    .bind(evidence.coverage as f64)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Removes descriptors of deleted local media. Pair metadata is pruned at the next sync.
pub async fn remove_media(cache: &Path, id: &str) {
    let _ = tokio::fs::remove_file(feature_path(cache, &format!("media:{id}"))).await;
}

async fn features(
    model: Arc<Extractor>,
    cache: &Path,
    id: &str,
    file: &Path,
    mime: &str,
) -> Result<Vec<Features>, String> {
    let target = feature_path(cache, id);
    if let Some(found) = read::<Vec<Features>>(&target).await {
        if found.len() <= 12 && found.iter().all(Features::valid) {
            return Ok(found);
        }
    }
    let images = frames::media_images(file, mime)
        .await
        .map_err(|e| e.code().to_string())?;
    let found = tokio::task::spawn_blocking(move || {
        images
            .iter()
            .map(|image| model.extract(image))
            .collect::<Result<Vec<_>, _>>()
    })
    .await
    .map_err(|e| e.to_string())??;
    write(&target, &found).await?;
    Ok(found)
}

pub async fn index(db: &SqlitePool, cache: &Path, media_dir: &Path) -> Result<(), String> {
    index_some(db, cache, media_dir, None).await
}
pub async fn index_media(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    id: &str,
) -> Result<(), String> {
    index_some(db, cache, media_dir, Some(id)).await
}
async fn index_some(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    only: Option<&str>,
) -> Result<(), String> {
    tokio::fs::create_dir_all(root(cache))
        .await
        .map_err(|e| e.to_string())?;
    let matching = Matching::load(db).await.map_err(|e| e.code().to_string())?;
    let files: HashMap<String, (String, String)> = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id, local_file_path, mime_type FROM telegram_media
         WHERE download_status = 'completed' AND local_file_path IS NOT NULL",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?
    .into_iter()
    .map(|(id, path, mime)| (id, (path, mime)))
    .collect();
    let model = model().await?;
    let mut scores = load(db).await.map_err(|e| e.code().to_string())?;
    let artworks: std::collections::HashSet<_> =
        matching.orders.iter().flat_map(|o| o.hashes()).collect();
    scores.pairs.retain(|key, _| {
        key.split_once(':')
            .is_some_and(|(sha, id)| artworks.contains(sha) && files.contains_key(id))
    });
    let mut memory: HashMap<String, Arc<Vec<Features>>> = HashMap::new();
    let mut unavailable = std::collections::HashSet::new();
    let mut changed = 0;
    for order in &matching.orders {
        let ranked = matching.candidates(order);
        // OCR remains the stronger discriminator for named designs. Do not dilute its ranking.
        if ranked.iter().any(|r| !r.words.is_empty()) {
            continue;
        }
        for candidate in ranked.into_iter().take(SHORTLIST) {
            let id = &candidate.media.info.id;
            if only.is_some_and(|only| only != id) {
                continue;
            }
            let Some((relative, mime)) = files.get(id) else {
                continue;
            };
            for sha in order.hashes() {
                let pair_key = key(sha, id);
                if scores.pairs.contains_key(&pair_key) {
                    continue;
                }
                let art_key = format!("art:{sha}");
                if unavailable.contains(&art_key) {
                    continue;
                }
                if !memory.contains_key(&art_key) {
                    match features(
                        model.clone(),
                        cache,
                        &art_key,
                        &sync::thumb_path(cache, sha),
                        "image/jpeg",
                    )
                    .await
                    {
                        Ok(found) => {
                            memory.insert(art_key.clone(), Arc::new(found));
                        }
                        Err(e) => {
                            unavailable.insert(art_key);
                            tracing::warn!(error = %e, "detail artwork unavailable");
                            continue;
                        }
                    }
                }
                let media_key = format!("media:{id}");
                if unavailable.contains(&media_key) {
                    continue;
                }
                if !memory.contains_key(&media_key) {
                    let path = crate::storage::safe_join(media_dir, relative)
                        .map_err(|e| e.code().to_string())?;
                    match features(model.clone(), cache, &media_key, &path, mime).await {
                        Ok(found) => {
                            memory.insert(media_key.clone(), Arc::new(found));
                        }
                        Err(e) => {
                            unavailable.insert(media_key);
                            tracing::warn!(error = %e, "detail media unavailable");
                            continue;
                        }
                    }
                }
                let a = memory[&art_key].clone();
                let b = memory[&media_key].clone();
                let best =
                    tokio::task::spawn_blocking(move || local_features::compare_views(&a, &b))
                        .await
                        .map_err(|e| e.to_string())?;
                // A cleanup may have removed this media while the CPU worker was running.
                if crate::telegram::library::file_of(db, id)
                    .await
                    .map_err(|e| e.code().to_string())?
                    .is_none()
                {
                    remove_media(cache, id).await;
                    continue;
                }
                save(db, sha, id, best).await?;
                scores.pairs.insert(pair_key, best);
                changed += 1;
            }
        }
    }
    tracing::info!(
        new_pairs = changed,
        cached_pairs = scores.pairs.len(),
        "detail matching indexed"
    );
    Ok(())
}

/// Extract once, then share these descriptors between shortlist summaries and geometry.
pub async fn extract_images(images: Vec<image::DynamicImage>) -> Result<Vec<Features>, String> {
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = SLOT.acquire().await.map_err(|e| e.to_string())?;
    let model = model().await?;
    let count = images.len();
    let started = std::time::Instant::now();
    let found = tokio::task::spawn_blocking(move || {
        images
            .iter()
            .map(|image| model.extract(image))
            .collect::<Result<Vec<_>, _>>()
    })
    .await
    .map_err(|e| e.to_string())??;
    drop(permit);
    tracing::info!(
        images = count,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "xfeat extracted"
    );
    Ok(found)
}

pub async fn cache_images(
    cache: &Path,
    id: &str,
    images: Vec<image::DynamicImage>,
) -> Result<Vec<Features>, String> {
    let path = feature_path(cache, id);
    if let Some(found) = read::<Vec<Features>>(&path).await {
        if found.len() <= 12 && found.iter().all(Features::valid) {
            return Ok(found);
        }
    }
    tokio::fs::create_dir_all(root(cache))
        .await
        .map_err(|e| e.to_string())?;
    let found = extract_images(images).await?;
    write(&path, &found).await?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn evidence_is_shared_by_screens_and_removed_with_media() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("app.sqlite"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO telegram_chats(account_id,chat_id,kind,title) VALUES(1,2,'group','test')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,media_type,mime_type,local_file_path,download_status)
            VALUES('m',1,2,1,'2026-12-08','photo','image/jpeg','m.jpg','completed')")
            .execute(&db).await.unwrap();
        let evidence = Evidence {
            matches: 20,
            inliers: 18,
            coverage: 0.5,
        };
        save(&db, "sha", "m", evidence).await.unwrap();
        let loaded = load(&db).await.unwrap();
        assert!(loaded.pairs[&key("sha", "m")].verified());
        let thumbnail = |_: &str| dir.path().join("preview.jpg");
        let dirs = crate::telegram::library::Dirs {
            media: dir.path(),
            evidence: dir.path(),
            thumbnail: &thumbnail,
        };
        crate::telegram::library::delete(&db, &dirs, &["m".into()])
            .await
            .unwrap();
        save(&db, "sha", "m", evidence).await.unwrap();
        assert!(load(&db).await.unwrap().pairs.is_empty());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artwork_pair_scores")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
}
