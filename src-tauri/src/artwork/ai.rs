//! Matching with a vision model served by Ollama on this computer. When a model is active its
//! answers replace the OCR/XFeat matches on screen. They are suggestions: nothing matched this way
//! is assigned or uploaded until the user confirms it.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::time::{Duration, Instant};

use base64::Engine;
use image::DynamicImage;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use super::{frames, store, sync, text_match};
use crate::core::{AppError, AppResult};

/// Longest side sent to the model.
const SIDE: u32 = 1024;
/// Artwork pictures the model looks at for one media. Every extra one is one more slow call.
const SHORTLIST: usize = 4;
const CHAT_TIMEOUT: Duration = Duration::from_secs(300);
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

const READ_PROMPT: &str = "These pictures show one product or one print design. \
Copy every word, name, date and number that is printed or engraved on it, exactly as written, \
keeping accents. Do not translate, correct or guess. Return an empty string if there is no lettering.";

const COMPARE_PROMPT: &str = "Image 1 is the print design of a custom order. Image 2 is a photo of \
a finished product. Decide whether the product in image 2 was made from the design in image 1. \
Names, dates and numbers must be identical: the same template with another name is NOT a match. \
The artwork, its layout and its figures must also agree. Ignore the background, lighting, angle \
and material colour. When unsure, answer false. Give confidence from 0 to 1 and a short reason in Vietnamese.";

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("Không kết nối được Ollama. Hãy kiểm tra Ollama đang chạy trên máy này")]
    Unavailable,
    #[error("Ollama báo lỗi: {0}")]
    Rejected(String),
    #[error("Model trả lời sai định dạng")]
    BadAnswer,
}

impl AiError {
    pub fn code(&self) -> &'static str {
        match self {
            AiError::Unavailable => "ARTWORK_AI_UNAVAILABLE",
            AiError::Rejected(_) | AiError::BadAnswer => "ARTWORK_AI_FAILED",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Verdict {
    #[serde(rename = "match")]
    pub matched: bool,
    #[serde(default)]
    pub confidence: f32,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Deserialize)]
struct Lettering {
    text: String,
}

pub struct Ollama {
    client: reqwest::Client,
    base: String,
    model: String,
}

/// Only an address of this computer is accepted, so order pictures never leave it.
pub fn normalize_url(input: &str) -> AppResult<String> {
    let invalid = || {
        AppError::Validation(
            "Địa chỉ Ollama phải là http trên máy này, ví dụ http://127.0.0.1:11434".into(),
        )
    };
    let parsed = url::Url::parse(input.trim()).map_err(|_| invalid())?;
    let local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if parsed.scheme() != "http"
        || !local
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != "/"
    {
        return Err(invalid());
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

impl Ollama {
    pub fn new(url: &str, model: &str) -> AppResult<Self> {
        // A system proxy must not sit between the app and this computer.
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(Self {
            client,
            base: normalize_url(url)?,
            model: model.to_string(),
        })
    }

    /// Names of the models downloaded into Ollama.
    pub async fn models(&self) -> Result<Vec<String>, AiError> {
        #[derive(Deserialize)]
        struct Tags {
            models: Vec<Tag>,
        }
        #[derive(Deserialize)]
        struct Tag {
            name: String,
        }
        let response = self
            .client
            .get(format!("{}/api/tags", self.base))
            .timeout(LIST_TIMEOUT)
            .send()
            .await
            .map_err(|_| AiError::Unavailable)?;
        let tags: Tags = checked(response)
            .await?
            .json()
            .await
            .map_err(|_| AiError::BadAnswer)?;
        Ok(tags.models.into_iter().map(|m| m.name).collect())
    }

    async fn chat<T: DeserializeOwned>(
        &self,
        prompt: &str,
        images: &[String],
        schema: serde_json::Value,
    ) -> Result<T, AiError> {
        #[derive(Deserialize)]
        struct Reply {
            message: Message,
        }
        #[derive(Deserialize)]
        struct Message {
            content: String,
        }
        let body = json!({
            "model": self.model,
            "stream": false,
            "think": false,
            "format": schema,
            "options": { "temperature": 0 },
            "messages": [{ "role": "user", "content": prompt, "images": images }],
        });
        let response = self
            .client
            .post(format!("{}/api/chat", self.base))
            .timeout(CHAT_TIMEOUT)
            .json(&body)
            .send()
            .await
            .map_err(|_| AiError::Unavailable)?;
        let reply: Reply = checked(response)
            .await?
            .json()
            .await
            .map_err(|_| AiError::BadAnswer)?;
        serde_json::from_str(&reply.message.content).map_err(|_| AiError::BadAnswer)
    }

    pub async fn read(&self, images: &[String]) -> Result<String, AiError> {
        let schema = json!({
            "type": "object",
            "properties": { "text": { "type": "string" } },
            "required": ["text"],
        });
        let lettering: Lettering = self.chat(READ_PROMPT, images, schema).await?;
        Ok(lettering.text)
    }

    pub async fn compare(&self, artwork: &str, media: &str) -> Result<Verdict, AiError> {
        let schema = json!({
            "type": "object",
            "properties": {
                "match": { "type": "boolean" },
                "confidence": { "type": "number" },
                "reason": { "type": "string" },
            },
            "required": ["match", "confidence", "reason"],
        });
        let images = [artwork.to_string(), media.to_string()];
        let mut verdict: Verdict = self.chat(COMPARE_PROMPT, &images, schema).await?;
        // Some models answer in percent.
        if verdict.confidence > 1.0 {
            verdict.confidence /= 100.0;
        }
        verdict.confidence = verdict.confidence.clamp(0.0, 1.0);
        Ok(verdict)
    }
}

async fn checked(response: reqwest::Response) -> Result<reqwest::Response, AiError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    #[derive(Deserialize)]
    struct Body {
        error: String,
    }
    let message = response
        .json::<Body>()
        .await
        .map(|b| b.error)
        .unwrap_or_else(|_| status.to_string());
    Err(AiError::Rejected(message.chars().take(200).collect()))
}

/// The picture as a base64 JPEG no larger than the model needs.
pub fn encode(image: &DynamicImage) -> Result<String, AiError> {
    let small = if image.width() > SIDE || image.height() > SIDE {
        image.thumbnail(SIDE, SIDE).to_rgb8()
    } else {
        image.to_rgb8()
    };
    let mut bytes = Cursor::new(Vec::new());
    small
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .map_err(|_| AiError::BadAnswer)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes.into_inner()))
}

/// The answers of the active model.
pub struct Scores {
    pairs: HashMap<(String, String), Verdict>,
    reads: HashMap<String, String>,
}

impl Scores {
    pub fn verdict(&self, sha: &str, media_id: &str) -> Option<&Verdict> {
        self.pairs.get(&(sha.to_string(), media_id.to_string()))
    }

    pub fn media_text(&self, media_id: &str) -> &str {
        self.reads
            .get(&media_key(media_id))
            .map_or("", String::as_str)
    }
}

fn art_key(sha: &str) -> String {
    format!("art:{sha}")
}

fn media_key(id: &str) -> String {
    format!("media:{id}")
}

/// `None` turns the built-in matching back on. Earlier answers are kept.
pub async fn set_active(db: &SqlitePool, model: Option<&str>) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO ai_state(id, model) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET model = ?1",
    )
    .bind(model)
    .execute(db)
    .await?;
    Ok(())
}

async fn reads(db: &SqlitePool, model: &str) -> AppResult<HashMap<String, String>> {
    Ok(
        sqlx::query_as::<_, (String, String)>("SELECT key, text FROM ai_reads WHERE model = ?")
            .bind(model)
            .fetch_all(db)
            .await?
            .into_iter()
            .collect(),
    )
}

/// `None` when no model is active.
pub async fn load(db: &SqlitePool) -> AppResult<Option<Scores>> {
    let model: Option<String> = sqlx::query_scalar("SELECT model FROM ai_state WHERE id = 1")
        .fetch_optional(db)
        .await?
        .flatten();
    let Some(model) = model else {
        return Ok(None);
    };
    let rows: Vec<(String, String, bool, f32, String)> = sqlx::query_as(
        "SELECT sha256, media_id, matched, confidence, reason FROM ai_pairs WHERE model = ?",
    )
    .bind(&model)
    .fetch_all(db)
    .await?;
    let pairs = rows
        .into_iter()
        .map(|(sha, id, matched, confidence, reason)| {
            let verdict = Verdict {
                matched,
                confidence,
                reason,
            };
            ((sha, id), verdict)
        })
        .collect();
    Ok(Some(Scores {
        pairs,
        reads: reads(db, &model).await?,
    }))
}

/// Characters of the words both readings contain.
pub fn shared_words(a: &str, b: &str) -> Vec<String> {
    let other: HashSet<String> = text_match::words(b)
        .into_iter()
        .map(|w| w.to_lowercase())
        .collect();
    let mut shared: Vec<String> = text_match::words(a)
        .into_iter()
        .filter(|w| other.contains(&w.to_lowercase()))
        .collect();
    shared.sort();
    shared.dedup();
    shared
}

fn closeness(a: &[Vec<f32>], b: &[Vec<f32>]) -> f32 {
    a.iter()
        .flat_map(|x| b.iter().map(move |y| (x, y)))
        .filter(|(x, y)| x.len() == y.len())
        .map(|(x, y)| x.iter().zip(y).map(|(x, y)| x * y).sum::<f32>())
        .fold(f32::MIN, f32::max)
}

async fn save_read(db: &SqlitePool, key: &str, model: &str, text: &str) -> AppResult<()> {
    sqlx::query("INSERT OR REPLACE INTO ai_reads(key, model, text) VALUES (?, ?, ?)")
        .bind(key)
        .bind(model)
        .bind(text)
        .execute(db)
        .await?;
    Ok(())
}

async fn artwork_picture(cache: &Path, sha: &str) -> Option<String> {
    let full = sync::full_artwork_path(cache, sha);
    let path = if full.is_file() {
        full
    } else {
        sync::thumb_path(cache, sha)
    };
    let bytes = tokio::fs::read(path).await.ok()?;
    encode(&image::load_from_memory(&bytes).ok()?).ok()
}

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error(transparent)]
    Ai(#[from] AiError),
    #[error(transparent)]
    App(#[from] AppError),
}

impl IndexError {
    pub fn code(&self) -> &'static str {
        match self {
            IndexError::Ai(e) => e.code(),
            IndexError::App(e) => e.code(),
        }
    }
}

impl From<sqlx::Error> for IndexError {
    fn from(error: sqlx::Error) -> Self {
        IndexError::App(error.into())
    }
}

/// Reads and compares what the active model has not seen yet. Every answer is saved at once, so an
/// interrupted run continues where it stopped. A media is compared with the few artworks whose
/// lettering and appearance are closest to it.
pub async fn index(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    ollama: &Ollama,
    progress: impl Fn(u8),
) -> Result<(), IndexError> {
    let model = ollama.model.as_str();
    let references = store::references(db).await?;
    let media: Vec<_> = store::media_vectors(db)
        .await?
        .into_iter()
        .filter(|m| m.info.confirmed_sub_barcode.is_none())
        .collect();
    let files: HashMap<String, (String, String)> = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id, local_file_path, mime_type FROM telegram_media
         WHERE download_status = 'completed' AND local_file_path IS NOT NULL",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(id, path, mime)| (id, (path, mime)))
    .collect();
    let mut known = reads(db, model).await?;
    let done: HashSet<(String, String)> =
        sqlx::query_as("SELECT sha256, media_id FROM ai_pairs WHERE model = ?")
            .bind(model)
            .fetch_all(db)
            .await?
            .into_iter()
            .collect();
    let total = (references.len() + media.len()).max(1);
    let mut step = 0;
    let (mut answered, mut failed) = (0usize, 0usize);
    let mut failure = None;

    for reference in &references {
        progress((step * 100 / total) as u8);
        step += 1;
        let key = art_key(&reference.sha256);
        if known.contains_key(&key) {
            continue;
        }
        let Some(picture) = artwork_picture(cache, &reference.sha256).await else {
            continue;
        };
        match ollama.read(&[picture]).await {
            Ok(text) => {
                save_read(db, &key, model, &text).await?;
                known.insert(key, text);
                answered += 1;
            }
            Err(AiError::BadAnswer) => {
                failed += 1;
                failure = Some(AiError::BadAnswer);
            }
            Err(error) => return Err(error.into()),
        }
    }

    for item in &media {
        progress((step * 100 / total) as u8);
        step += 1;
        let id = &item.info.id;
        let Some((relative, mime)) = files.get(id) else {
            continue;
        };
        let wanted: Vec<_> = references
            .iter()
            .filter(|r| {
                r.orders
                    .iter()
                    .any(|o| !item.rejected.contains(&o.sub_barcode))
            })
            .collect();
        if wanted.is_empty() {
            continue;
        }
        let key = media_key(id);
        // Nothing left to do: do not decode the file again.
        if known.contains_key(&key) {
            let text = &known[&key];
            let pending = shortlist(&wanted, &known, text, &item.frames)
                .iter()
                .any(|sha| !done.contains(&((*sha).to_string(), id.clone())));
            if !pending {
                continue;
            }
        }
        let Ok(path) = crate::storage::safe_join(media_dir, relative) else {
            continue;
        };
        let Ok(images) = frames::media_images(&path, mime).await else {
            continue;
        };
        let pictures = images.iter().map(encode).collect::<Result<Vec<_>, _>>()?;
        if pictures.is_empty() {
            continue;
        }
        let text = match known.get(&key) {
            Some(text) => text.clone(),
            None => match ollama.read(&pictures).await {
                Ok(text) => {
                    save_read(db, &key, model, &text).await?;
                    answered += 1;
                    text
                }
                Err(AiError::BadAnswer) => {
                    failed += 1;
                    failure = Some(AiError::BadAnswer);
                    continue;
                }
                Err(error) => return Err(error.into()),
            },
        };
        for sha in shortlist(&wanted, &known, &text, &item.frames) {
            if done.contains(&(sha.to_string(), id.clone())) {
                continue;
            }
            let Some(artwork) = artwork_picture(cache, sha).await else {
                continue;
            };
            let started = Instant::now();
            let mut best: Option<Verdict> = None;
            // A video has two sides; one matching frame is enough.
            for picture in &pictures {
                match ollama.compare(&artwork, picture).await {
                    Ok(verdict) => {
                        let matched = verdict.matched;
                        if best.as_ref().is_none_or(|b| matched && !b.matched) {
                            best = Some(verdict);
                        }
                        if matched {
                            break;
                        }
                    }
                    Err(AiError::BadAnswer) => {
                        failed += 1;
                        failure = Some(AiError::BadAnswer);
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            let Some(verdict) = best else {
                continue;
            };
            answered += 1;
            sqlx::query(
                "INSERT OR REPLACE INTO ai_pairs
                   (sha256, media_id, model, matched, confidence, reason, elapsed_ms)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(sha)
            .bind(id)
            .bind(model)
            .bind(verdict.matched)
            .bind(verdict.confidence)
            .bind(&verdict.reason)
            .bind(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
            .execute(db)
            .await?;
        }
    }
    progress(100);
    // A model that never answers usefully (for example one without vision) must be reported.
    match failure {
        Some(error) if answered == 0 && failed > 0 => Err(error.into()),
        _ => Ok(()),
    }
}

/// The artwork pictures worth showing the model: most shared lettering first, then appearance.
fn shortlist<'a>(
    references: &[&'a store::Reference],
    known: &HashMap<String, String>,
    media_text: &str,
    media_frames: &[Vec<f32>],
) -> Vec<&'a str> {
    let mut scored: Vec<(usize, f32, &str)> = references
        .iter()
        .map(|r| {
            let artwork_text = known.get(&art_key(&r.sha256)).map_or("", String::as_str);
            let shared = shared_words(artwork_text, media_text)
                .iter()
                .map(|w| w.chars().count())
                .sum();
            (
                shared,
                closeness(&r.vectors, media_frames),
                r.sha256.as_str(),
            )
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
    scored.truncate(SHORTLIST);
    scored.into_iter().map(|(_, _, sha)| sha).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_this_computer() {
        assert_eq!(
            normalize_url(" http://127.0.0.1:11434/ ").unwrap(),
            "http://127.0.0.1:11434"
        );
        assert!(normalize_url("http://localhost:11434").is_ok());
        for bad in [
            "https://127.0.0.1:11434",
            "http://192.168.1.10:11434",
            "http://example.com",
            "http://127.0.0.1:11434/api",
            "http://user:pass@127.0.0.1",
        ] {
            assert!(normalize_url(bad).is_err(), "should reject {bad}");
        }
    }

    #[test]
    fn reads_the_verdict_field_named_match() {
        let v: Verdict =
            serde_json::from_str(r#"{"match":true,"confidence":0.9,"reason":"ok"}"#).unwrap();
        assert!(v.matched);
    }
}
