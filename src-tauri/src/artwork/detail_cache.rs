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
use super::{cutout, frames, sync};

pub(super) async fn model() -> Result<Arc<Extractor>, String> {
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

pub(super) fn photo_pair_version() -> String {
    format!("{}:photo-tone128-v1", local_features::VERSION)
}
fn pair_version(mime: &str) -> String {
    if mime.starts_with("video/") {
        local_features::VERSION.into()
    } else {
        photo_pair_version()
    }
}
async fn reuse_verified_photo_scores(db: &SqlitePool) -> Result<(), String> {
    sqlx::query("INSERT OR IGNORE INTO artwork_pair_scores(artwork_sha,media_id,model_version,matches,inliers,coverage)
        SELECT s.artwork_sha,s.media_id,?,s.matches,s.inliers,s.coverage FROM artwork_pair_scores s
        JOIN telegram_media m ON m.id=s.media_id WHERE s.model_version=? AND m.mime_type NOT LIKE 'video/%'
        AND s.inliers>=12 AND s.inliers>=0.35*s.matches AND s.coverage>=0.08")
        .bind(photo_pair_version()).bind(local_features::VERSION).execute(db).await.map_err(|e|e.to_string())?;
    Ok(())
}

pub async fn load(db: &SqlitePool) -> crate::core::AppResult<Scores> {
    let rows: Vec<(String, String, i64, i64, f64)> = sqlx::query_as(
        "SELECT s.artwork_sha,s.media_id,s.matches,s.inliers,s.coverage
         FROM artwork_pair_scores s JOIN telegram_media m ON m.id=s.media_id
         WHERE m.download_status='completed' AND (
           s.model_version=CASE WHEN m.mime_type LIKE 'video/%' THEN ? ELSE ? END
           OR (m.mime_type NOT LIKE 'video/%' AND s.model_version=? AND s.inliers>=12
               AND s.inliers>=0.35*s.matches AND s.coverage>=0.08
               AND NOT EXISTS(SELECT 1 FROM artwork_pair_scores newer WHERE newer.artwork_sha=s.artwork_sha AND newer.media_id=s.media_id AND newer.model_version=?)))",
    )
    .bind(local_features::VERSION)
    .bind(photo_pair_version())
    .bind(local_features::VERSION)
    .bind(photo_pair_version())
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

async fn save(
    db: &SqlitePool,
    sha: &str,
    id: &str,
    mime: &str,
    evidence: Evidence,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO artwork_pair_scores
        (artwork_sha,media_id,model_version,matches,inliers,coverage)
        SELECT ?1,id,?3,?4,?5,?6 FROM telegram_media WHERE id=?2 AND download_status='completed'
        ON CONFLICT(artwork_sha,media_id,model_version) DO UPDATE SET
          matches=excluded.matches,inliers=excluded.inliers,coverage=excluded.coverage",
    )
    .bind(sha)
    .bind(id)
    .bind(pair_version(mime))
    .bind(evidence.matches as i64)
    .bind(evidence.inliers as i64)
    .bind(evidence.coverage as f64)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Sampling is part of a video's feature cache key; photos keep their existing cached features.
pub(super) fn media_feature_id(id: &str, mime: &str) -> String {
    if mime.starts_with("video/") {
        format!("media:{id}:video{}", frames::VIDEO_FRAMES)
    } else {
        format!("media:{id}")
    }
}

/// Removes descriptors of deleted local media. Pair metadata is pruned at the next sync.
pub async fn remove_media(cache: &Path, id: &str) {
    let _ = tokio::fs::remove_file(feature_path(cache, &format!("media:{id}:tone128"))).await;
    for mime in ["image/jpeg", "video/mp4"] {
        let _ = tokio::fs::remove_file(feature_path(cache, &media_feature_id(id, mime))).await;
    }
}

fn binary_view(image: &image::DynamicImage) -> image::DynamicImage {
    let rgb = image.to_rgb8();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(
        rgb.width(),
        rgb.height(),
        |x, y| {
            let value = if rgb.get_pixel(x, y).0.iter().any(|&c| c < 128) {
                0
            } else {
                255
            };
            image::Rgb([value, value, value])
        },
    ))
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
    let is_artwork = id.starts_with("art:");
    let tone128 = id.ends_with(":tone128");
    let found = tokio::task::spawn_blocking(move || {
        let records: Vec<_> = if is_artwork {
            images
                .into_iter()
                .flat_map(cutout::artwork_views)
                .map(|i| (i, None))
                .collect()
        } else {
            cutout::media_view_records(images)
        };
        records
            .iter()
            .map(|(image, parent)| {
                let image = if tone128 {
                    binary_view(image)
                } else {
                    image.clone()
                };
                let mut f = model.extract(&image)?;
                f.component_of = *parent;
                Ok(f)
            })
            .collect::<Result<Vec<_>, String>>()
    })
    .await
    .map_err(|e| e.to_string())??;
    write(&target, &found).await?;
    Ok(found)
}

/// Second look for a product that is small in the frame: crop both pictures around the agreeing
/// points and compare again, with the design taken off its sheet and then with the whole artwork.
/// `artwork` and `frames_seen` are the descriptors of those two files.
pub(super) async fn closer_look(
    model: Arc<Extractor>,
    artwork: Arc<Vec<Features>>,
    frames_seen: Arc<Vec<Features>>,
    artwork_file: &Path,
    media_file: &Path,
    mime: &str,
) -> Result<Option<Evidence>, String> {
    // Decoding (FFmpeg for a video) is only worth it when some frame looked promising.
    let promising = {
        let (artwork, frames_seen) = (artwork.clone(), frames_seen.clone());
        tokio::task::spawn_blocking(move || {
            local_features::zoom_target(&artwork, &frames_seen).map(|target| target.is_some())
        })
        .await
        .map_err(|e| e.to_string())??
    };
    if !promising {
        return Ok(None);
    }
    let decode = |e: frames::FrameError| e.code().to_string();
    let drawings = frames::media_images(artwork_file, "image/jpeg")
        .await
        .map_err(decode)?;
    let images = frames::media_images(media_file, mime)
        .await
        .map_err(decode)?;
    tokio::task::spawn_blocking(move || {
        let images = if frames_seen.len() > images.len() {
            cutout::media_views(images)
        } else {
            images
        };
        let Some(whole) = drawings.first() else {
            return Ok(None);
        };
        for drawing in &cutout::artwork_views(whole.clone()) {
            let features = [model.extract(drawing)?];
            let Some(target) = local_features::zoom_target(&features, &frames_seen)? else {
                continue;
            };
            let Some(photo) = images.get(target.frame) else {
                continue;
            };
            let (Some(drawing), Some(photo)) = (
                local_features::zoom(drawing, target.artwork_region),
                local_features::zoom(photo, target.frame_region),
            ) else {
                continue;
            };
            let evidence =
                local_features::compare(&model.extract(&drawing)?, &model.extract(&photo)?)?;
            if evidence.confirmed_closer() {
                return Ok(Some(evidence));
            }
        }
        Ok(None)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub async fn index(db: &SqlitePool, cache: &Path, media_dir: &Path) -> Result<(), String> {
    index_some(db, cache, media_dir, None, false).await
}
pub async fn index_media(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    id: &str,
) -> Result<(), String> {
    index_some(db, cache, media_dir, Some(id), false).await
}
/// Batch automation verifies every candidate, including OCR hits, before assigning any file.
pub async fn index_all(db: &SqlitePool, cache: &Path, media_dir: &Path) -> Result<(), String> {
    index_some(db, cache, media_dir, None, true).await
}
async fn index_some(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    only: Option<&str>,
    exhaustive: bool,
) -> Result<(), String> {
    tokio::fs::create_dir_all(root(cache))
        .await
        .map_err(|e| e.to_string())?;
    reuse_verified_photo_scores(db).await?;
    let mut matching = Matching::load(db).await.map_err(|e| e.code().to_string())?;
    if exhaustive {
        let reconsider:Vec<String>=sqlx::query_scalar("SELECT a.media_id FROM artwork_confirmations a WHERE a.assignment_source='automatic' AND a.approved_at IS NULL AND NOT EXISTS(SELECT 1 FROM uploaded_media u WHERE u.media_id=a.media_id)")
            .fetch_all(db).await.map_err(|e|e.to_string())?;
        for media in &mut matching.media {
            if reconsider.contains(&media.info.id) {
                media.info.confirmed_sub_barcode = None;
            }
        }
    }
    let files: HashMap<String, (String, String)> = sqlx::query_as::<_, (String, String, String)>(
        "SELECT m.id, m.local_file_path, m.mime_type FROM telegram_media m
         JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
         WHERE m.download_status = 'completed' AND m.local_file_path IS NOT NULL AND c.workflow='media' AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id)",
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
        // OCR settles only its own media. Keep the full geometry budget for the other media.
        for candidate in ranked
            .into_iter()
            .filter(|r| {
                exhaustive
                    || r.words.is_empty()
                    || !matching.identity_verified(&order.order.sub_barcode, &r.media.info.id)
            })
            .take(if exhaustive { usize::MAX } else { SHORTLIST })
        {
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
                        &{
                            let full = sync::full_artwork_path(cache, sha);
                            if full.is_file() {
                                full
                            } else {
                                sync::thumb_path(cache, sha)
                            }
                        },
                        "image/jpeg",
                    )
                    .await
                    {
                        Ok(found) => {
                            memory.insert(art_key.clone(), Arc::new(found));
                        }
                        Err(e) => {
                            if exhaustive {
                                return Err(e);
                            }
                            unavailable.insert(art_key);
                            tracing::warn!(error = %e, "detail artwork unavailable");
                            continue;
                        }
                    }
                }
                let media_key = media_feature_id(id, mime);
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
                            if exhaustive {
                                return Err(e);
                            }
                            unavailable.insert(media_key);
                            tracing::warn!(error = %e, "detail media unavailable");
                            continue;
                        }
                    }
                }
                let a = memory[&art_key].clone();
                let b = memory[&media_key].clone();
                let mut best = {
                    let (a, b) = (a.clone(), b.clone());
                    tokio::task::spawn_blocking(move || local_features::compare_views(&a, &b))
                        .await
                        .map_err(|e| e.to_string())??
                };
                if !best.verified() {
                    let path = crate::storage::safe_join(media_dir, relative)
                        .map_err(|e| e.code().to_string())?;
                    let full = sync::full_artwork_path(cache, sha);
                    let drawing = if full.is_file() {
                        full
                    } else {
                        sync::thumb_path(cache, sha)
                    };
                    match closer_look(model.clone(), a.clone(), b, &drawing, &path, mime).await {
                        Ok(Some(found)) => best = found,
                        Ok(None) => {}
                        Err(e) if exhaustive => return Err(e),
                        Err(e) => tracing::warn!(error = %e, "closer look failed"),
                    }
                }
                if !best.verified() && !mime.starts_with("video/") {
                    let tone_key = format!("media:{id}:tone128");
                    if !memory.contains_key(&tone_key) && !unavailable.contains(&tone_key) {
                        let path = crate::storage::safe_join(media_dir, relative)
                            .map_err(|e| e.code().to_string())?;
                        match features(model.clone(), cache, &tone_key, &path, mime).await {
                            Ok(found) => {
                                memory.insert(tone_key.clone(), Arc::new(found));
                            }
                            Err(e) if exhaustive => return Err(e),
                            Err(_) => {
                                unavailable.insert(tone_key.clone());
                            }
                        }
                    }
                    if let Some(tone) = memory.get(&tone_key).cloned() {
                        let a = a.clone();
                        let candidate = tokio::task::spawn_blocking(move || {
                            local_features::compare_views(&a, &tone)
                        })
                        .await
                        .map_err(|e| e.to_string())??;
                        if (candidate.verified(), candidate.inliers)
                            > (best.verified(), best.inliers)
                        {
                            best = candidate;
                        }
                    }
                }
                // A cleanup may have removed this media while the CPU worker was running.
                if crate::telegram::library::file_of(db, id)
                    .await
                    .map_err(|e| e.code().to_string())?
                    .is_none()
                {
                    remove_media(cache, id).await;
                    continue;
                }
                save(db, sha, id, mime, best).await?;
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
    extract(images, false).await
}
async fn extract(images: Vec<image::DynamicImage>, media: bool) -> Result<Vec<Features>, String> {
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = SLOT.acquire().await.map_err(|e| e.to_string())?;
    let model = model().await?;
    let count = images.len();
    let started = std::time::Instant::now();
    let found = tokio::task::spawn_blocking(move || {
        let records: Vec<_> = if media {
            cutout::media_view_records(images)
        } else {
            images.into_iter().map(|i| (i, None)).collect()
        };
        records
            .iter()
            .map(|(image, parent)| {
                let mut f = model.extract(image)?;
                f.component_of = *parent;
                Ok(f)
            })
            .collect::<Result<Vec<_>, String>>()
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
    let found = extract(images, id.starts_with("media:")).await?;
    write(&path, &found).await?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires FALSE_MATCH_TASK; read-only cached views and real videos"]
    async fn unrelated_videos_remain_rejected_after_closer_look() {
        let root = PathBuf::from(std::env::var("FALSE_MATCH_TASK").unwrap());
        let cases: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("cases.json")).unwrap()).unwrap();
        let model = Arc::new(Extractor::new().unwrap());
        for case in cases.as_array().unwrap() {
            let a: Vec<Features> = serde_json::from_value(case["a"].clone()).unwrap();
            let b: Vec<Features> = serde_json::from_value(case["b"].clone()).unwrap();
            for artwork in &a {
                for frame in &b {
                    assert!(!local_features::compare(artwork, frame).unwrap().verified());
                }
            }
            assert!(!local_features::compare_views(&a, &b).unwrap().verified());
            let closer = closer_look(
                model.clone(),
                Arc::new(a),
                Arc::new(b),
                Path::new(case["artwork_path"].as_str().unwrap()),
                Path::new(case["media_path"].as_str().unwrap()),
                "video/mp4",
            )
            .await
            .unwrap();
            println!("false match {} closer: {closer:?}", case["media"]);
            assert!(
                closer.is_none(),
                "cropping must not revive the unrelated product"
            );
        }
    }

    /// Read-only diagnostic on explicitly supplied files; never accesses the app database/server.
    #[tokio::test]
    #[ignore = "requires ARTWORK_SAMPLE, MEDIA_SAMPLE and PAIR_REPORT; local images only"]
    async fn diagnose_local_artwork_pair() {
        let art_path = PathBuf::from(std::env::var("ARTWORK_SAMPLE").unwrap());
        let media_path = PathBuf::from(std::env::var("MEDIA_SAMPLE").unwrap());
        let art = frames::media_images(&art_path, "image/png")
            .await
            .unwrap()
            .remove(0);
        let media = frames::media_images(&media_path, "image/jpeg")
            .await
            .unwrap()
            .remove(0);
        let model = Arc::new(Extractor::new().unwrap());
        let report = PathBuf::from(std::env::var("PAIR_REPORT").unwrap());
        let views_dir = report.with_extension("views");
        std::fs::create_dir_all(&views_dir).unwrap();
        for (name, image) in [("artwork", &art), ("photo", &media)] {
            if let Some((subject, bounds)) = cutout::matching_subject(image) {
                println!("{name} matching_subject {bounds:?}");
                subject
                    .save(views_dir.join(format!("{name}-subject.png")))
                    .unwrap();
            }
        }
        let production = cutout::artwork_views(art.clone());
        for (i, view) in production.iter().enumerate() {
            view.save(views_dir.join(format!("artwork-{i}.png")))
                .unwrap();
        }
        let names = [
            "whole",
            "design_view",
            "panel_1",
            "panel_2",
            "panel_3",
            "panel_4",
        ];
        let mut drawings: Vec<_> = production
            .into_iter()
            .enumerate()
            .map(|(i, image)| (names[i], image))
            .collect();
        let mut photos = vec![("whole", media.clone())];
        if let Some(cut) = cutout::photo_view(&media) {
            photos.push(("photo_view", cut));
        }
        let extract = |items: &Vec<(&str, image::DynamicImage)>| {
            items
                .iter()
                .map(|(_, image)| model.extract(image).unwrap())
                .collect::<Vec<_>>()
        };
        let a = Arc::new(extract(&drawings));
        let b = Arc::new(extract(&photos));
        let baseline = local_features::compare_views(&a, &b).unwrap();
        let closer = closer_look(
            model.clone(),
            a.clone(),
            b.clone(),
            &art_path,
            &media_path,
            "image/jpeg",
        )
        .await
        .unwrap();
        // A diagnostic ablation, not production behavior: compare each half of the design sheet.
        let half = art.width() / 2;
        for (name, x, width) in [
            ("left_half", 0, half),
            ("right_half", half, art.width() - half),
        ] {
            let image = art.crop_imm(x, 0, width, art.height());
            let cut = cutout::design_view(&image);
            drawings.push((name, image));
            if let Some(cut) = cut {
                drawings.push((
                    if x == 0 {
                        "left_design"
                    } else {
                        "right_design"
                    },
                    cut,
                ));
            }
        }
        let all_a = extract(&drawings);
        let mut pairs = Vec::new();
        for (i, a) in all_a.iter().enumerate() {
            for (j, b) in b.iter().enumerate() {
                let evidence = local_features::compare(a, b).unwrap();
                let cosine: f32 = a
                    .summary()
                    .iter()
                    .zip(b.summary())
                    .map(|(x, y)| x * y)
                    .sum();
                pairs.push(serde_json::json!({"artwork":drawings[i].0,"photo":photos[j].0,"evidence":evidence,
                    "verified":evidence.verified(),"promising":evidence.promising(),"shortlist_cosine":cosine}));
            }
        }
        let dimensions = |items: &Vec<(&str, image::DynamicImage)>| {
            items.iter().map(|(name,image)|
            serde_json::json!({"view":name,"width":image.width(),"height":image.height()})).collect::<Vec<_>>()
        };
        let report = serde_json::json!({"version":local_features::VERSION,"baseline":baseline,"baseline_verified":baseline.verified(),
            "closer_look":closer,"artwork_views":dimensions(&drawings),"photo_views":dimensions(&photos),"pairs":pairs});
        std::fs::write(
            std::env::var("PAIR_REPORT").unwrap(),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
        println!("{report}");
    }

    #[tokio::test]
    #[ignore = "requires ARTWORK_SAMPLE, MEDIA_SAMPLE, NEGATIVE_SAMPLES; real unframed product regression"]
    async fn unframed_product_matches_fresh_and_cached_artwork_and_rejects_unrelated_photos() {
        let art_path = PathBuf::from(std::env::var("ARTWORK_SAMPLE").unwrap());
        let media_path = PathBuf::from(std::env::var("MEDIA_SAMPLE").unwrap());
        let art = frames::decode(&std::fs::read(&art_path).unwrap()).unwrap();
        assert!(
            cutout::matching_subject(&art).is_none(),
            "an unframed product is not mounting hardware"
        );
        let extractor = Arc::new(Extractor::new().unwrap());
        let dir = tempfile::tempdir().unwrap();
        tokio::fs::create_dir_all(root(dir.path())).await.unwrap();
        let a = features(
            extractor.clone(),
            dir.path(),
            "art:unframed",
            &art_path,
            "image/jpeg",
        )
        .await
        .unwrap();
        let cached = features(
            extractor.clone(),
            dir.path(),
            "art:unframed",
            &art_path,
            "image/jpeg",
        )
        .await
        .unwrap();
        let b = features(
            extractor.clone(),
            dir.path(),
            "media:positive",
            &media_path,
            "image/jpeg",
        )
        .await
        .unwrap();
        let evidence = local_features::compare_views(&a, &b).unwrap();
        println!("unframed fresh {evidence:?}");
        assert!(evidence.verified());
        assert!(local_features::compare_views(&cached, &b)
            .unwrap()
            .verified());
        let negatives: Vec<String> = serde_json::from_slice(
            &std::fs::read(std::env::var("NEGATIVE_SAMPLES").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!negatives.is_empty());
        for (i, path) in negatives.iter().enumerate() {
            let negative = features(
                extractor.clone(),
                dir.path(),
                &format!("media:negative-{i}"),
                Path::new(path),
                "image/jpeg",
            )
            .await
            .unwrap();
            let evidence = local_features::compare_views(&a, &negative).unwrap();
            println!("unrelated {i} {evidence:?}");
            assert!(!evidence.verified(), "unrelated photo {path}");
        }
    }

    #[tokio::test]
    #[ignore = "requires ARTWORK_SAMPLE, MEDIA_SAMPLE, NEGATIVE_SAMPLES; local photo regression"]
    async fn multi_design_sheet_matches_real_photo_and_rejects_unrelated_photos() {
        let art_path = PathBuf::from(std::env::var("ARTWORK_SAMPLE").unwrap());
        let photo_path = PathBuf::from(std::env::var("MEDIA_SAMPLE").unwrap());
        let art = frames::media_images(&art_path, "image/png")
            .await
            .unwrap()
            .remove(0);
        let photo = frames::media_images(&photo_path, "image/jpeg")
            .await
            .unwrap()
            .remove(0);
        let extractor = Arc::new(Extractor::new().unwrap());
        let mut photos = vec![photo.clone()];
        if let Some(cut) = cutout::photo_view(&photo) {
            photos.push(cut);
        }
        let b: Vec<_> = photos
            .iter()
            .map(|im| extractor.extract(im).unwrap())
            .collect();
        let full_views = cutout::artwork_views(art.clone());
        assert!(full_views.len() >= 4 && full_views.len() <= 6);
        let a: Vec<_> = full_views
            .iter()
            .map(|im| extractor.extract(im).unwrap())
            .collect();
        let evidence = local_features::compare_views(&a, &b).unwrap();
        println!("fresh artwork: {evidence:?}");
        assert!(evidence.verified());
        // The cached JPEG used after a version bump must work too, without a network download.
        let mut encoded = std::io::Cursor::new(Vec::new());
        art.thumbnail(2048, 2048)
            .to_rgb8()
            .write_to(&mut encoded, image::ImageFormat::Jpeg)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cached = dir.path().join("art.jpg");
        std::fs::write(&cached, encoded.into_inner()).unwrap();
        tokio::fs::create_dir_all(root(dir.path())).await.unwrap();
        let cached_features = features(
            extractor.clone(),
            dir.path(),
            "art:sheet",
            &cached,
            "image/jpeg",
        )
        .await
        .unwrap();
        let cached_evidence = local_features::compare_views(&cached_features, &b).unwrap();
        println!("cached JPEG: {cached_evidence:?}");
        assert!(cached_evidence.verified());
        let negative_paths: Vec<String> = serde_json::from_slice(
            &std::fs::read(std::env::var("NEGATIVE_SAMPLES").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!negative_paths.is_empty());
        for path in negative_paths {
            let image = frames::media_images(Path::new(&path), "image/jpeg")
                .await
                .unwrap()
                .remove(0);
            let mut views = vec![image.clone()];
            if let Some(cut) = cutout::photo_view(&image) {
                views.push(cut);
            }
            let negative: Vec<_> = views
                .iter()
                .map(|im| extractor.extract(im).unwrap())
                .collect();
            let evidence = local_features::compare_views(&a, &negative).unwrap();
            println!(
                "negative {}: {evidence:?}",
                Path::new(&path).file_name().unwrap().to_string_lossy()
            );
            assert!(!evidence.verified(), "unrelated photo: {path}");
        }
    }

    #[tokio::test]
    async fn text_matches_do_not_skip_or_consume_the_geometry_shortlist() {
        use crate::artwork::store::{self, NewOrder};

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
        store::replace_orders(
            &db,
            &[NewOrder {
                sub_barcode: "order".into(),
                pw_order_id: None,
                order_name: None,
                product_type: None,
                sku: None,
                refs: vec![("design", "https://example.com/art.png".into())],
            }],
        )
        .await
        .unwrap();
        let vectors = vec![vec![1.0, 0.0]];
        store::save_ready(&db, "https://example.com/art.png", "sha", &vectors)
            .await
            .unwrap();
        store::save_artwork_text(&db, "sha", "MASON").await.unwrap();
        tokio::fs::create_dir_all(root(dir.path())).await.unwrap();
        let test_image =
            image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(192, 128, |x, y| {
                let v = ((x * 79 + y * 131 + (x * y) % 37) % 256) as u8;
                image::Rgb([v, v.wrapping_add(50), v.wrapping_add(100)])
            }));
        let descriptors = vec![Extractor::new().unwrap().extract(&test_image).unwrap()];
        write(&feature_path(dir.path(), "art:sha"), &descriptors)
            .await
            .unwrap();
        // More OCR hits than the shortlist limit, followed by two unreadable media.
        for n in 0..SHORTLIST + 3 {
            let id = format!("media-{n}");
            sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,media_type,mime_type,local_file_path,download_status)
                    VALUES(?1,1,2,?2,'2026-12-08','photo','image/jpeg',?1,'completed')")
                    .bind(&id).bind(n as i64).execute(&db).await.unwrap();
            store::save_media(&db, &id, Ok(&vectors)).await.unwrap();
            store::save_media_text(&db, &id, Ok(if n <= SHORTLIST { "MASON" } else { "" }))
                .await
                .unwrap();
            write(
                &feature_path(dir.path(), &format!("media:{id}")),
                &descriptors,
            )
            .await
            .unwrap();
        }
        let last = format!("media-{}", SHORTLIST + 2);
        // Realtime scanning of just the new media must work with an existing OCR hit too.
        index_media(&db, dir.path(), dir.path(), &last)
            .await
            .unwrap();
        assert!(load(&db).await.unwrap().pairs[&key("sha", &last)].verified());
        index(&db, dir.path(), dir.path()).await.unwrap();
        let scores = load(&db).await.unwrap();
        assert_eq!(scores.pairs.len(), 2);
        assert!(scores.pairs.values().all(|e| e.verified()));
        let matching = Matching::load(&db).await.unwrap();
        // Both unreadable personalized media were geometrically checked, but cannot be offered
        // without independently verifying their lettering.
        assert_eq!(matching.ranked(&matching.orders[0]).len(), SHORTLIST + 1);
        // Automatic mode must also verify every OCR hit, with no shortlist/page limit.
        index_all(&db, dir.path(), dir.path()).await.unwrap();
        let exhaustive = load(&db).await.unwrap();
        assert_eq!(exhaustive.pairs.len(), SHORTLIST + 3);
        assert!(exhaustive.pairs.values().all(|e| e.verified()));
    }

    #[tokio::test]
    async fn new_photo_policy_reuses_valid_evidence_but_retries_old_misses() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("test.sqlite"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO telegram_chats(account_id,chat_id,kind,title) VALUES(1,2,'group','test')",
        )
        .execute(&db)
        .await
        .unwrap();
        for (n, id, mime) in [
            (1, "good", "image/jpeg"),
            (2, "miss", "image/jpeg"),
            (3, "video", "video/mp4"),
        ] {
            sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,media_type,mime_type,download_status) VALUES(?,1,2,?,'2026-12-09',?,?, 'completed')")
                .bind(id).bind(n).bind(if mime.starts_with("video/"){"video"}else{"photo"}).bind(mime).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO artwork_pair_scores VALUES('sha',?,?,20,?,0.5)")
                .bind(id)
                .bind(local_features::VERSION)
                .bind(if id == "miss" { 0 } else { 18 })
                .execute(&db)
                .await
                .unwrap();
        }
        let before = load(&db).await.unwrap();
        assert_eq!(before.pairs.len(), 2);
        assert!(!before.pairs.contains_key(&key("sha", "miss")));
        reuse_verified_photo_scores(&db).await.unwrap();
        let copied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM artwork_pair_scores WHERE model_version=?")
                .bind(photo_pair_version())
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(copied, 1);
        save(
            &db,
            "sha",
            "miss",
            "image/jpeg",
            Evidence {
                matches: 13,
                inliers: 13,
                coverage: 0.2,
            },
        )
        .await
        .unwrap();
        let after = load(&db).await.unwrap();
        assert_eq!(after.pairs.len(), 3);
        assert!(after.pairs[&key("sha", "miss")].verified());
    }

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
        save(&db, "sha", "m", "image/jpeg", evidence).await.unwrap();
        let loaded = load(&db).await.unwrap();
        assert!(loaded.pairs[&key("sha", "m")].verified());
        let thumbnail = |_: &str| dir.path().join("preview.jpg");
        let dirs = crate::telegram::library::Dirs {
            media: dir.path(),
            thumbnail: &thumbnail,
        };
        crate::telegram::library::delete(&db, &dirs, &["m".into()])
            .await
            .unwrap();
        save(&db, "sha", "m", "image/jpeg", evidence).await.unwrap();
        assert!(load(&db).await.unwrap().pairs.is_empty());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artwork_pair_scores")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
}
