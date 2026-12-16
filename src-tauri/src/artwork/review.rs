//! A second look, started by hand, at the files no order got: each is compared with every design,
//! not only its shortlist, and may use another model. Another model also reads the lettering of the
//! designs and of those files again, so the name check does not rest on what the first one read.
//! Readings and verdicts are saved under the model in use, so suggestions, reasons and automatic
//! upload treat them like any other.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use futures_util::future::join_all;
use serde::Serialize;
use sqlx::SqlitePool;

use super::ai::{self, IndexError, Vilao, LABEL_SIDE, MAX_DESIGNS, MAX_PICTURES};
use super::{explain, frames, store};

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Files with no order that were looked at.
    pub files: usize,
    pub designs: usize,
    /// Files the model found a design for.
    pub matched: usize,
    /// Files without a complete answer; they can be reviewed again.
    pub failed: usize,
    pub items: Vec<ReviewedFile>,
}

/// One line of the report.
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewedFile {
    pub media_id: String,
    /// The chat and time it arrived, to find it on the Albums page.
    pub name: String,
    pub matched: bool,
    pub details: Vec<String>,
}

struct Leftover {
    id: String,
    name: String,
    rejected: Vec<String>,
    pictures: Vec<String>,
}

#[derive(Default)]
struct Found {
    best: Option<(String, f32, String)>,
    reason: String,
    /// Designs it got an answer about.
    seen: Vec<String>,
    incomplete: bool,
}

/// `model` is the one in use, whose verdicts the app shows; `ai` is the one that looks again.
pub async fn run(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    ai: &Vilao,
    model: &str,
) -> Result<Summary, IndexError> {
    let references = store::references(db).await?;
    let files: HashMap<String, (String, String)> = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id, local_file_path, mime_type FROM telegram_media
         WHERE download_status = 'completed' AND local_file_path IS NOT NULL",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(id, path, mime)| (id, (path, mime)))
    .collect();
    let mut summary = Summary {
        designs: references.len(),
        ..Summary::default()
    };
    if references.is_empty() {
        return Ok(summary);
    }
    let leftovers: Vec<_> = store::media_items(db)
        .await?
        .into_iter()
        .filter(|m| m.info.confirmed_sub_barcode.is_none())
        .collect();

    if leftovers.is_empty() {
        return Ok(summary);
    }
    if ai.model_name() != model {
        reread_designs(db, cache, ai, model, &references).await?;
    }

    let mut group: Vec<Leftover> = Vec::new();
    let mut held = 0;
    for item in leftovers {
        let Some((relative, mime)) = files.get(&item.info.id) else {
            continue;
        };
        let Ok(path) = crate::storage::safe_join(media_dir, relative) else {
            continue;
        };
        // Every frame of a video this time: the one used before may not have shown enough.
        let Ok(images) = frames::media_images(&path, mime).await else {
            continue;
        };
        let pictures = images
            .iter()
            .map(ai::encode)
            .collect::<Result<Vec<_>, _>>()?;
        if pictures.is_empty() {
            continue;
        }
        if !group.is_empty() && held + pictures.len() > MAX_PICTURES {
            compare(db, cache, ai, model, &references, &group, &mut summary).await?;
            group.clear();
            held = 0;
        }
        held += pictures.len();
        group.push(Leftover {
            name: format!("{} · {}", item.info.chat_title, item.info.message_date),
            id: item.info.id,
            rejected: item.rejected,
            pictures,
        });
    }
    if !group.is_empty() {
        compare(db, cache, ai, model, &references, &group, &mut summary).await?;
    }
    let ids: Vec<&str> = summary.items.iter().map(|i| i.media_id.as_str()).collect();
    let mut details = explain::explain(db, &ids).await?;
    for item in &mut summary.items {
        item.details = details.remove(&item.media_id).unwrap_or_default();
    }
    // What was found first.
    summary.items.sort_by_key(|i| !i.matched);
    Ok(summary)
}

/// The designs' lettering as the reviewing model reads it, `MAX_DESIGNS` to a question.
async fn reread_designs(
    db: &SqlitePool,
    cache: &Path,
    ai: &Vilao,
    model: &str,
    references: &[store::Reference],
) -> Result<(), IndexError> {
    for chunk in references.chunks(MAX_DESIGNS) {
        let known = ai::reads(db, ai.model_name()).await?;
        let mut items = Vec::new();
        for reference in chunk {
            let key = ai::art_key(&reference.sha256);
            // Read by this model before: the picture is not needed.
            let pictures = if known.contains_key(&key) {
                Vec::new()
            } else {
                match ai::artwork_picture(cache, &reference.sha256, LABEL_SIDE).await {
                    Some(picture) => vec![picture],
                    None => continue,
                }
            };
            items.push((key, pictures));
        }
        let items: Vec<(String, &[String])> = items
            .iter()
            .map(|(key, pictures)| (key.clone(), pictures.as_slice()))
            .collect();
        reread(db, ai, model, &items).await?;
    }
    Ok(())
}

/// Reads with the reviewing model what it has not read yet, and puts its readings in place of
/// those of the model in use. One left out of the answer keeps the earlier reading.
async fn reread(
    db: &SqlitePool,
    ai: &Vilao,
    model: &str,
    items: &[(String, &[String])],
) -> Result<(), IndexError> {
    let reviewer = ai.model_name();
    let mut known = ai::reads(db, reviewer).await?;
    let unread: Vec<&(String, &[String])> = items
        .iter()
        .filter(|(key, _)| !known.contains_key(key))
        .collect();
    // One to a question, so that no reading can land on another picture.
    for group in unread.chunks(3) {
        let answers = join_all(group.iter().map(|item| async move {
            let pictures = [item.1];
            ai.read_products(&pictures).await
        }))
        .await;
        let mut fatal = None;
        for ((key, _), answer) in group.iter().zip(answers) {
            match answer {
                Ok(readings) => {
                    let Some(reading) = readings.into_iter().flatten().next() else {
                        continue;
                    };
                    ai::save_read(db, key, reviewer, &reading).await?;
                    known.insert(key.clone(), reading);
                }
                Err(ai::AiError::BadAnswer) => {}
                Err(error) => fatal = Some(error),
            }
        }
        if let Some(error) = fatal {
            return Err(error.into());
        }
    }
    for (key, _) in items {
        if let Some(reading) = known.get(key) {
            ai::save_read(db, key, model, reading).await?;
        }
    }
    Ok(())
}

/// Asks about one group of files against all designs, `MAX_DESIGNS` to a question.
async fn compare(
    db: &SqlitePool,
    cache: &Path,
    ai: &Vilao,
    model: &str,
    references: &[store::Reference],
    group: &[Leftover],
    summary: &mut Summary,
) -> Result<(), IndexError> {
    let mut found: Vec<Found> = group.iter().map(|_| Found::default()).collect();
    let mut fatal = None;
    if ai.model_name() != model {
        let files: Vec<(String, &[String])> = group
            .iter()
            .map(|l| (ai::media_key(&l.id), l.pictures.as_slice()))
            .collect();
        reread(db, ai, model, &files).await?;
    }
    let products: Vec<&[String]> = group.iter().map(|l| l.pictures.as_slice()).collect();
    for chunk in references.chunks(MAX_DESIGNS) {
        let mut shas = Vec::new();
        let mut designs = Vec::new();
        for reference in chunk {
            if let Some(picture) = ai::artwork_picture(cache, &reference.sha256, LABEL_SIDE).await {
                shas.push(reference);
                designs.push(picture);
            }
        }
        if designs.is_empty() {
            continue;
        }
        let picks = match ai.pick(&designs, &products).await {
            Ok(picks) => picks,
            Err(ai::AiError::BadAnswer) => {
                found.iter_mut().for_each(|f| f.incomplete = true);
                continue;
            }
            Err(error) => {
                found.iter_mut().for_each(|f| f.incomplete = true);
                fatal = Some(error);
                break;
            }
        };
        for ((leftover, pick), found) in group.iter().zip(picks).zip(&mut found) {
            let Some(pick) = pick else {
                found.incomplete = true;
                continue;
            };
            let allowed = |r: &store::Reference| {
                r.orders
                    .iter()
                    .any(|o| !leftover.rejected.contains(&o.sub_barcode))
            };
            found
                .seen
                .extend(shas.iter().filter(|r| allowed(r)).map(|r| r.sha256.clone()));
            found.reason = pick.reason.clone();
            let chosen = pick
                .choice
                .checked_sub(1)
                .and_then(|i| shas.get(i))
                .filter(|r| allowed(r));
            if let Some(chosen) = chosen {
                if found.best.as_ref().is_none_or(|b| pick.confidence > b.1) {
                    found.best = Some((chosen.sha256.clone(), pick.confidence, pick.reason));
                }
            }
        }
    }
    // What was paid for is kept, also when a later question failed.
    for (leftover, found) in group.iter().zip(found) {
        summary.files += 1;
        if found.best.is_some() {
            summary.matched += 1;
        } else if found.incomplete {
            summary.failed += 1;
        }
        save(db, model, ai.model_name(), &leftover.id, &found).await?;
        summary.items.push(ReviewedFile {
            media_id: leftover.id.clone(),
            name: leftover.name.clone(),
            matched: found.best.is_some(),
            details: Vec::new(),
        });
    }
    match fatal {
        Some(error) => Err(error.into()),
        None => Ok(()),
    }
}

/// A match replaces the earlier answer. "No match" never takes an earlier match away, and is only
/// recorded when every question was answered.
async fn save(
    db: &SqlitePool,
    model: &str,
    reviewer: &str,
    media_id: &str,
    found: &Found,
) -> Result<(), IndexError> {
    let mut tx = db.begin().await?;
    if let Some((sha, confidence, reason)) = &found.best {
        sqlx::query(
            "INSERT OR REPLACE INTO ai_pairs
               (sha256, media_id, model, matched, confidence, reason, elapsed_ms)
             VALUES (?, ?, ?, 1, ?, ?, 0)",
        )
        .bind(sha)
        .bind(media_id)
        .bind(model)
        .bind(confidence)
        .bind(format!("Rà soát ({reviewer}): {reason}"))
        .execute(&mut *tx)
        .await?;
    }
    if !found.incomplete {
        let best = found.best.as_ref().map(|b| b.0.as_str());
        let mut done = HashSet::new();
        for sha in &found.seen {
            if Some(sha.as_str()) == best || !done.insert(sha) {
                continue;
            }
            sqlx::query(
                "INSERT INTO ai_pairs
                   (sha256, media_id, model, matched, confidence, reason, elapsed_ms)
                 VALUES (?, ?, ?, 0, 0, ?, 0)
                 ON CONFLICT(sha256, media_id, model)
                 DO UPDATE SET reason = excluded.reason WHERE ai_pairs.matched = 0",
            )
            .bind(sha)
            .bind(media_id)
            .bind(model)
            .bind(format!("Rà soát ({reviewer}): {}", found.reason))
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artwork::matching::AUTO_CONFIDENCE;

    async fn verdict(db: &SqlitePool, sha: &str) -> (bool, String) {
        sqlx::query_as("SELECT matched, reason FROM ai_pairs WHERE sha256 = ?")
            .bind(sha)
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn no_match_keeps_an_earlier_match() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::database::MIGRATOR.run(&db).await.unwrap();
        let mut found = Found {
            best: Some(("a".into(), AUTO_CONFIDENCE, "giống".into())),
            seen: vec!["a".into(), "b".into()],
            reason: "khác".into(),
            incomplete: false,
        };
        save(&db, "main", "other", "m1", &found).await.unwrap();
        assert!(verdict(&db, "a").await.0);
        assert!(!verdict(&db, "b").await.0);

        found.best = None;
        save(&db, "main", "other", "m1", &found).await.unwrap();
        assert_eq!(
            verdict(&db, "a").await,
            (true, "Rà soát (other): giống".to_string())
        );
    }
}
