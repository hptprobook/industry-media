//! Re-read lettering only when independent geometry strongly agrees. No fuzzy names are accepted.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use image::DynamicImage;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use super::local_features::{Evidence, VERSION};
use super::ocr::{TextBlock, TextReader};
use super::{cutout, detail_cache, frames, matching::Matching, personalization, sync};

const READER_VERSION: &str = "line-crops-v1";
const MAX_LINES: usize = 12;
const RECTIFIED_VERSION: &str = "rectified-single-design-v1";
mod rectified;

#[derive(Default)]
pub(super) struct Rechecks(HashMap<String, (String, Vec<String>, bool)>);

pub(super) fn strong(e: Evidence) -> bool {
    e.verified()
        && e.inliers >= 40
        && e.inliers as f32 >= e.matches as f32 * 0.65
        && e.coverage >= 0.15
}

pub(super) fn digest(raw: &str, variants: Option<&[String]>, media: &str) -> String {
    let source = serde_json::to_vec(&(raw, variants, media)).unwrap_or_default();
    format!("{:x}", Sha256::digest(source))
}

impl Rechecks {
    #[cfg(test)]
    pub(super) fn fixture(sha: &str, id: &str, source: String, words: Vec<String>) -> Self {
        Self(HashMap::from([(
            detail_cache::key(sha, id),
            (source, words, false),
        )]))
    }

    pub(super) fn get(
        &self,
        sha: &str,
        id: &str,
        source: &str,
        e: Evidence,
    ) -> Option<Vec<String>> {
        let (saved, words, rectified) = self.0.get(&detail_cache::key(sha, id))?;
        ((if *rectified { e.verified() } else { strong(e) })
            && saved == source
            && personalization::distinctive(words))
        .then(|| words.clone())
    }
}

pub(super) async fn load(db: &SqlitePool) -> crate::core::AppResult<Rechecks> {
    let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
        "SELECT artwork_sha,media_id,source_digest,words,reader_version FROM artwork_identity_rechecks WHERE model_version=? AND reader_version IN (?,?)",
    ).bind(VERSION).bind(READER_VERSION).bind(RECTIFIED_VERSION).fetch_all(db).await?;
    Ok(Rechecks(
        rows.into_iter()
            .filter_map(|(sha, id, source, json, reader)| {
                serde_json::from_str(&json)
                    .ok()
                    .filter(|words: &Vec<String>| !words.is_empty())
                    .map(|words| {
                        (
                            detail_cache::key(&sha, &id),
                            (source, words, reader == RECTIFIED_VERSION),
                        )
                    })
            })
            .collect(),
    ))
}

/// Crops retain every line of an identity. Replacing a single line must not drop another name/date.
async fn readings(image: &DynamicImage, reader: &dyn TextReader) -> Result<Vec<String>, String> {
    let blocks = super::ocr::read_blocks(image.clone())
        .await
        .map_err(|e| e.code().to_string())?;
    let mut readings = vec![reader
        .read(vec![image.clone()])
        .await
        .map_err(|e| e.code().to_string())?];
    let eligible: Vec<_> = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| personalization::meaningful(&personalization::tokens(&b.text)))
        .collect();
    if eligible.len() > MAX_LINES {
        return Ok(readings);
    }
    // Each crop is a complete rereading: all name lines must agree in the same view.
    for (padding, scale) in [(0.05, 1), (0.25, 1), (0.05, 2), (0.25, 2), (0.6, 2)] {
        let mut lines: Vec<_> = blocks.iter().map(|b| b.text.clone()).collect();
        for &(i, block) in &eligible {
            let Some(crop) = line_crop(image, block, padding, scale) else {
                continue;
            };
            lines[i] = reader
                .read(vec![crop])
                .await
                .map_err(|e| e.code().to_string())?;
        }
        readings.push(lines.join("\n"));
    }
    Ok(readings)
}

fn line_crop(
    image: &DynamicImage,
    block: &TextBlock,
    pad: f32,
    scale: u32,
) -> Option<DynamicImage> {
    let (w, h) = (image.width() as f32, image.height() as f32);
    if ![block.x, block.y, block.width, block.height]
        .iter()
        .all(|n| n.is_finite())
    {
        return None;
    }
    let margin = block.height * h * pad;
    let x = (block.x * w - margin).clamp(0.0, w) as u32;
    let y = (block.y * h - margin).clamp(0.0, h) as u32;
    let cw = (block.width * w + 2.0 * margin).min(w - x as f32).max(0.0) as u32;
    let ch = (block.height * h + 2.0 * margin).min(h - y as f32).max(0.0) as u32;
    if cw == 0 || ch == 0 {
        return None;
    }
    let crop = image.crop_imm(x, y, cw, ch);
    Some(crop.resize(
        (cw * scale).min(2400),
        (ch * scale).min(1200),
        image::imageops::FilterType::CatmullRom,
    ))
}

fn signature(text: &str) -> Vec<String> {
    let mut words = personalization::tokens(text);
    words.sort();
    words
}

/// The original artwork OCR is the anchor: a panel's stray stroke cannot rewrite it. At least
/// one new reading must corroborate it. Photos need two matching crop readings;
/// videos need a strict majority of frames (one frame gets at most one vote).
fn reconcile(art: &[String], media: &[Vec<String>], anchor: &str) -> Option<Vec<String>> {
    let mut counts: HashMap<Vec<String>, usize> = HashMap::new();
    for read in art {
        let key = signature(read);
        if personalization::distinctive(&key) {
            *counts.entry(key).or_default() += 1;
        }
    }
    let frames = media.len();
    let anchor = signature(anchor);
    let winners: Vec<_> = counts
        .into_iter()
        .filter(|(identity, n)| *n >= 2 && *identity == anchor)
        .filter_map(|(identity, _)| {
            let required = if frames == 1 { 2 } else { 1 };
            let votes = media
                .iter()
                .filter(|reads| {
                    reads.iter().filter(|r| signature(r) == identity).count() >= required
                })
                .count();
            let accepted = if frames == 1 {
                votes == 1
            } else {
                votes >= 2 && votes * 2 > frames
            };
            accepted.then_some(identity)
        })
        .collect();
    if winners.len() == 1 {
        winners.into_iter().next()
    } else {
        None
    }
}

async fn recover(
    art: &DynamicImage,
    media: &[DynamicImage],
    raw: &str,
    reader: &dyn TextReader,
) -> Result<Option<Vec<String>>, String> {
    // Multi-design sheets keep their existing exact per-panel/group rules. Do not merge identities.
    if cutout::text_panels(art).len() != 1 {
        return Ok(None);
    }
    let mut art_reads = readings(art, reader).await?;
    art_reads.push(raw.to_string());
    let mut media_reads = Vec::new();
    for image in media {
        media_reads.push(readings(image, reader).await?);
    }
    Ok(reconcile(&art_reads, &media_reads, raw))
}

/// Only failed identities with strong geometric support get the bounded extra OCR work.
pub(super) async fn index(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    reader: &dyn TextReader,
) -> Result<(), String> {
    if !reader.available() {
        return Ok(());
    }
    let matching = Matching::load(db).await.map_err(|e| e.code().to_string())?;
    let rows:Vec<(String,String,String,String,String,Option<String>,String,i64,i64,f64)>=sqlx::query_as(
        "SELECT DISTINCT s.artwork_sha,s.media_id,m.local_file_path,m.mime_type,t.text,v.variants,COALESCE(mt.text,''),s.matches,s.inliers,s.coverage
         FROM artwork_pair_scores s JOIN artwork_files f ON f.sha256=s.artwork_sha
         JOIN artwork_refs r ON r.url=f.url JOIN artwork_texts t ON t.sha256=s.artwork_sha
         LEFT JOIN artwork_text_variants v ON v.sha256=s.artwork_sha
         JOIN telegram_media m ON m.id=s.media_id LEFT JOIN media_texts mt ON mt.media_id=m.id
         WHERE s.model_version=CASE WHEN m.mime_type LIKE 'video/%' THEN ? ELSE ? END AND m.download_status='completed' AND m.local_file_path IS NOT NULL
         AND s.inliers>=12 AND s.coverage>=0.08"
    ).bind(VERSION).bind(detail_cache::photo_pair_version()).fetch_all(db).await.map_err(|e|e.to_string())?;
    let mut seen = HashSet::new();
    for (sha, id, path, mime, raw, json, text, matches, inliers, coverage) in rows {
        if !matching.media.iter().any(|m| m.info.id == id) {
            continue;
        }
        if !seen.insert(detail_cache::key(&sha, &id)) {
            continue;
        }
        let e = Evidence {
            matches: matches.max(0) as usize,
            inliers: inliers.max(0) as usize,
            coverage: coverage as f32,
        };
        if !e.verified() {
            continue;
        }
        let reader_version = if strong(e) {
            READER_VERSION
        } else {
            RECTIFIED_VERSION
        };
        if matching.orders.iter().any(|o| {
            o.hashes().any(|s| s == sha) && matching.identity_verified(&o.order.sub_barcode, &id)
        }) {
            continue;
        }
        let variants: Option<Vec<String>> =
            json.as_deref().and_then(|v| serde_json::from_str(v).ok());
        if variants.as_ref().is_some_and(|v| v.len() > 1) {
            continue;
        }
        let source = digest(&raw, variants.as_deref(), &text);
        let cached:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM artwork_identity_rechecks WHERE artwork_sha=? AND media_id=? AND model_version=? AND reader_version=? AND source_digest=?)")
            .bind(&sha).bind(&id).bind(VERSION).bind(reader_version).bind(&source).fetch_one(db).await.map_err(|e|e.to_string())?;
        if cached {
            continue;
        }
        let file = crate::storage::safe_join(media_dir, &path).map_err(|e| e.code().to_string())?;
        let art_file = sync::full_artwork_path(cache, &sha);
        let bytes = tokio::fs::read(&art_file)
            .await
            .map_err(|e| e.to_string())?;
        let Some(art) = frames::decode(&bytes) else {
            continue;
        };
        let media = frames::media_images(&file, &mime)
            .await
            .map_err(|e| e.code().to_string())?;
        let words = if mime.starts_with("video/") && media.len() < 2 {
            Vec::new()
        } else {
            if strong(e) {
                recover(&art, &media, &raw, reader)
                    .await?
                    .unwrap_or_default()
            } else {
                rectified::recover(&art, &media, reader)
                    .await?
                    .unwrap_or_default()
            }
        };
        sqlx::query("INSERT INTO artwork_identity_rechecks(artwork_sha,media_id,model_version,reader_version,source_digest,words) SELECT ?,id,?,?,?,? FROM telegram_media WHERE id=? AND download_status='completed' ON CONFLICT(artwork_sha,media_id,model_version,reader_version) DO UPDATE SET source_digest=excluded.source_digest,words=excluded.words")
            .bind(&sha).bind(VERSION).bind(reader_version).bind(source).bind(serde_json::to_string(&words).map_err(|e|e.to_string())?).bind(&id).execute(db).await.map_err(|e|e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reads(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn exact_crop_consensus_recovers_cooper_without_fuzzy_names() {
        let art = reads(&["Coopers", "Cooper", "Coopers", "Coopess", "Cooper"]);
        assert_eq!(
            reconcile(
                &art,
                &[reads(&["loopes", "Cooper", "Cooper", "looper"])],
                "Cooper"
            ),
            Some(vec!["cooper".into()])
        );
        assert!(reconcile(&art, &[reads(&["Coopers", "Coopers"])], "Cooper").is_none());
        assert!(reconcile(&art, &[reads(&["Cooper", "loopes"])], "Cooper").is_none());
    }
    #[test]
    fn frames_vote_individually_and_conflicting_names_are_not_discarded() {
        let art = reads(&["Cooper", "Cooper"]);
        assert!(reconcile(
            &art,
            &[reads(&["Cooper"]), reads(&["Cooper"]), reads(&["Coopes"])],
            "Cooper"
        )
        .is_some());
        assert!(reconcile(
            &art,
            &[
                reads(&["Cooper", "Cooper", "Cooper"]),
                reads(&["Carter"]),
                reads(&["Carter"])
            ],
            "Cooper"
        )
        .is_none());
        assert!(reconcile(
            &reads(&["Dan Feist Adam Cogdill", "Dan Feist Adam Cogdill"]),
            &[reads(&["Dan Feist Jeff Haidex", "Dan Feist Jeff Haidex"])],
            "Dan Feist Adam Cogdill"
        )
        .is_none());
        assert!(reconcile(
            &art,
            &[reads(&["Cooper Carter", "Cooper Carter"])],
            "Cooper"
        )
        .is_none());
    }
    #[test]
    fn rectified_proof_still_requires_geometry_and_matching_source() {
        let key = detail_cache::key("sha", "media");
        let saved = Rechecks(HashMap::from([(
            key,
            ("source".into(), vec!["pryc".into()], true),
        )]));
        let e = Evidence {
            matches: 21,
            inliers: 21,
            coverage: 0.23,
        };
        assert_eq!(
            saved.get("sha", "media", "source", e),
            Some(vec!["pryc".into()])
        );
        assert!(saved.get("sha", "media", "changed", e).is_none());
        assert!(saved
            .get(
                "sha",
                "media",
                "source",
                Evidence {
                    coverage: 0.01,
                    ..e
                }
            )
            .is_none());
        assert_ne!(signature("Pryc"), signature("Prye"));
        assert_ne!(signature("Cooper"), signature("Coopers"));
    }
    #[tokio::test]
    async fn cache_is_pair_specific_versioned_and_invalidated_by_changed_ocr() {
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
        sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,media_type,mime_type) VALUES('media',1,2,1,'2026-12-09','photo','image/jpeg')").execute(&db).await.unwrap();
        let source = digest("Cooper", Some(&["Coopers".into()]), "loopes");
        sqlx::query("INSERT INTO artwork_identity_rechecks VALUES('sha','media',?,?,?,?)")
            .bind(VERSION)
            .bind(READER_VERSION)
            .bind(&source)
            .bind("[\"cooper\"]")
            .execute(&db)
            .await
            .unwrap();
        let saved = load(&db).await.unwrap();
        let evidence = Evidence {
            matches: 108,
            inliers: 103,
            coverage: 0.234,
        };
        assert_eq!(
            saved.get("sha", "media", &source, evidence),
            Some(vec!["cooper".into()])
        );
        assert!(saved
            .get("sha", "another-media", &source, evidence)
            .is_none());
        assert!(saved
            .get("another-sha", "media", &source, evidence)
            .is_none());
        assert!(saved
            .get("sha", "media", &digest("Carter", None, "loopes"), evidence)
            .is_none());
        assert!(saved
            .get(
                "sha",
                "media",
                &source,
                Evidence {
                    inliers: 17,
                    ..evidence
                }
            )
            .is_none());
        sqlx::query("DELETE FROM telegram_media WHERE id='media'")
            .execute(&db)
            .await
            .unwrap();
        assert!(load(&db).await.unwrap().0.is_empty());
    }
}
