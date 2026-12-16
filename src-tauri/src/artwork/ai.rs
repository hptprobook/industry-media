//! Matching with a vision model bought through ViLao (an OpenAI-compatible API). It is the only
//! recognition of artwork and product pictures: this computer downloads, resizes and cuts frames.
//! Answers are suggestions; automatic upload only takes the sure ones (see `matching`). Order
//! pictures leave the computer and every request costs money, so answers are cached per model.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::future::join_all;
use image::DynamicImage;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use super::matching::{same_lettering, AUTO_CONFIDENCE};
use super::{frames, store, sync, text_match, waiting};
use crate::core::{AppError, AppResult};
use crate::security::SecretStore;

/// Longest side sent to the model.
const SIDE: u32 = 1024;
/// Label text is small, so packaging photos are sent larger than artwork.
pub const LABEL_SIDE: u32 = 1600;
const ORDER_CODE_PROMPT: &str = "Each picture is labelled \"Photo N\" and shows a different packed \
order. For every number on its own, find the order number on the printed sheet in that picture: it \
is the value on the row labelled OrderID, which is the first row right under the heading GENERAL \
INFORMATION. The row label may be cut off or covered (for example \"rder ID\"); the value under the \
heading is still the order number. Copy the whole value exactly as printed, character by character, \
including any hyphen and suffix such as \"-2\". Never take a tracking number, a barcode number or \
any other number, never guess a character you cannot see clearly, and never carry a value over from \
another picture. Answer with only a JSON object {\"photos\": [{\"photo\": integer, \
\"label_found\": true if the sheet or its OrderID row is in the picture, \"codes\": [every distinct \
order number on it]}]} with one entry per number. Leave codes empty when the value is unreadable.";
const TRANSCRIBE_PROMPT: &str = "Copy every character in this picture exactly, in reading order. \
Do not correct or guess anything. Answer with JSON only: {\"text\": \"...\"}.";

/// What the model saw on the OrderID row of a packaging photo.
#[derive(Debug, Default, Deserialize)]
pub struct LabelRead {
    #[serde(default)]
    pub label_found: bool,
    #[serde(default)]
    pub codes: Vec<String>,
}
/// Designs kept for one media after comparing readings.
const SHORTLIST: usize = 6;
/// Designs offered in one question, which covers the shortlists of all its media.
pub const MAX_DESIGNS: usize = 16;
/// Product pictures in one question. ViLao charges a minimum per request, so fewer, fuller
/// questions cost less.
pub const MAX_PICTURES: usize = 30;
/// Pictures in one reading question. Nothing is compared there, so it can hold more.
const MAX_READ_PICTURES: usize = 30;
/// Questions in flight at once.
const PARALLEL: usize = 3;
const CHAT_TIMEOUT: Duration = Duration::from_secs(180);
const LIST_TIMEOUT: Duration = Duration::from_secs(20);
const BASE_URL: &str = "https://api.vilao.ai/v1";
/// Name of the API key in the OS keychain. It is never written to the config file.
pub const KEY_SECRET: &str = "vilao.api_key";
/// Waits before asking again after a rate limit or a server error.
const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(3), Duration::from_secs(10)];
/// A model that cannot read pictures is stopped here instead of being paid for every file.
const MAX_UNUSABLE_ANSWERS: usize = 3;

const READ_PROMPT: &str = "These pictures show one product or one print design. \
In \"text\", copy every word, name, date and number that is printed or engraved on it, exactly as \
written, keeping accents. On artwork sheets, copy only lettering belonging to the finished design: \
omit dimension annotations and units (such as 9,5 in, 10in, 3.5 inches, cm or mm), measurement \
lines/arrows, fire-roasting processing notes, and colour swatches, colour-guide labels and paint \
codes (such as GY24, TDP141, RAL codes or hex colours). These production annotations are not \
product lettering. Keep all names, dates, slogans and numbers actually part of the design, even \
if a word also names a colour or process. Read stylized names letter by letter; never replace an \
unfamiliar name with a familiar one. Do not translate, correct or guess. In \"subject\", list up to 8 lowercase \
English keywords for the figures, objects, theme and layout drawn on it, ignoring the material, the \
background and the camera angle. Answer with only a JSON object \
{\"text\": string, \"subject\": string}, using an empty string when there is nothing.";

const READ_BATCH_PROMPT: &str = "Each picture is labelled \"Product N\"; pictures with the same \
number show the same product, and different numbers may be different products. For every number, \
copy into \"text\" every word, name, date and number printed or engraved on that product, exactly \
as written, keeping accents. If a picture is an artwork sheet, even when labelled Product N, \
copy only lettering belonging to the finished design: omit dimension annotations and units \
(such as 9,5 in, 10in, 3.5 inches, cm or mm), measurement lines/arrows, fire-roasting processing \
notes, and colour swatches, colour-guide labels and paint codes (such as GY24, TDP141, RAL codes \
or hex colours). These production annotations are not product lettering. Keep all names, dates, \
slogans and numbers actually part of the design, even if a word also names a colour or process. \
Read stylized names letter by letter; never replace an unfamiliar name with a familiar one. \
Do not translate, correct or guess. In \"subject\", list up to 14 \
lowercase English keywords that would tell this design apart from a similar one: each figure, how \
many, their pose and what they hold, each object, the outline shape, the base, the border and where \
the lettering sits, ignoring the material, the background and the camera angle. Never mix up what belongs to different numbers. \
Leave stakes, hanging chains, hooks and screws out of \"subject\": they are accessories, not part of \
the design. \
Answer with only a JSON object {\"products\": [{\"product\": integer, \"text\": string, \
\"subject\": string}]} with one entry per number.";

const PICK_PROMPT: &str =
    "Each picture labelled \"Design N\" is the print design of a different custom order. Each \
picture labelled \"Product N\" shows a finished product; pictures with the same number show the \
same product, and different numbers may be made from different designs. For every product number, \
judged on its own, decide which design it was made from. Names, dates and numbers must be \
identical: the same template with another name is NOT a match. The artwork, its layout and its \
figures must also agree. Sharing a theme or a few objects is NOT enough: compare the complete \
composition, object shapes, relative positions and every design inscription on both sides. \
On artwork sheets, ignore production annotations: dimensions and units (9,5 in, 10in, inches, \
cm, mm), measurement lines/arrows, fire-roasting processing notes, colour swatches, colour-guide \
labels and paint codes (GY24, TDP141, RAL codes, hex colours). Do not require those annotations \
on the finished product or count them as missing/added design elements. This exception applies \
only to production annotations, never to actual design lettering, names, dates or slogans. \
Accessories are not part of the design either: stakes or posts that hold a sign in the ground, \
hanging chains, ropes, hooks, screws, and the tabs or holes they attach to. A product photographed \
without them, or with them apart, still matches; never count them as missing, added or different. \
Read stylized names letter by letter; do not assume two different names are equal or replace an \
unfamiliar name with a familiar one. If a name cannot be verified, use choice 0. Reject any \
missing or added major element, such as a clock, or any missing, added or changed name or phrase. \
For example, a house/keys/SOLD clock design does NOT match a house/keys/SOLD nameplate with \
JAMIE SERHANT and no clock. When the pictures agree in every figure and detail and one name \
differs only by a letter that the lettering style can explain, choose that design and give both \
spellings in the reason. A single crest initial repeating the same complete name is allowed; \
it never excuses a different or incomplete name. Ignore the background, lighting, angle and material colour. Use choice 0 \
when no design fits or when unsure. Answer with only a JSON object {\"products\": [{\"product\": \
integer, \"choice\": design number, \"confidence\": number from 0 to 1, \"reason\": text in \
Vietnamese of at most 60 words naming the figures, details and layout that agree, the lettering \
read on the design and on the product, and every difference; with choice 0 name the closest design \
and what differs}]} with one entry per product number.";

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("Không kết nối được ViLao. Hãy kiểm tra mạng")]
    Unavailable,
    #[error("Chưa nhập API key ViLao trong Cài đặt")]
    MissingKey,
    #[error("API key ViLao không đúng hoặc đã bị tắt")]
    Unauthorized,
    #[error("Tài khoản ViLao đã hết số dư")]
    NoBalance,
    #[error("Model này chưa được thêm vào API key trên ViLao")]
    NotSubscribed,
    #[error("ViLao báo lỗi: {0}")]
    Rejected(String),
    #[error("Model trả lời sai định dạng. Model cần đọc được ảnh")]
    BadAnswer,
}

impl AiError {
    /// Whether only this request failed; otherwise ViLao cannot be used at all for now.
    pub fn of_this_picture(&self) -> bool {
        matches!(self, AiError::Rejected(_) | AiError::BadAnswer)
    }

    pub fn code(&self) -> &'static str {
        match self {
            AiError::Unavailable => "ARTWORK_AI_UNAVAILABLE",
            AiError::MissingKey | AiError::Unauthorized => "ARTWORK_AI_KEY",
            AiError::NoBalance => "ARTWORK_AI_BALANCE",
            AiError::NotSubscribed | AiError::Rejected(_) | AiError::BadAnswer => {
                "ARTWORK_AI_FAILED"
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Verdict {
    pub matched: bool,
    pub confidence: f32,
    pub reason: String,
}

/// The model's answer to which design a product was made from.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct Pick {
    /// 1-based position in the designs shown; 0 when none fits.
    pub choice: usize,
    #[serde(default)]
    pub confidence: f32,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Deserialize)]
struct Lettering {
    #[serde(default)]
    text: String,
    #[serde(default)]
    subject: String,
}

#[derive(Deserialize)]
struct Products<T> {
    #[serde(alias = "photos")]
    products: Vec<Numbered<T>>,
}

#[derive(Deserialize)]
struct Numbered<T> {
    #[serde(alias = "photo")]
    product: usize,
    #[serde(flatten)]
    value: T,
}

/// Answers in product order. A number that is missing or given twice stays `None`, so that media is
/// asked about again instead of receiving another one's answer.
fn per_product<T>(answer: Products<T>, count: usize) -> Result<Vec<Option<T>>, AiError> {
    let mut times = vec![0usize; count];
    let mut values: Vec<Option<T>> = (0..count).map(|_| None).collect();
    for entry in answer.products {
        let Some(index) = entry.product.checked_sub(1).filter(|i| *i < count) else {
            continue;
        };
        if let (Some(seen), Some(slot)) = (times.get_mut(index), values.get_mut(index)) {
            *seen += 1;
            *slot = (*seen == 1).then_some(entry.value);
        }
    }
    if values.iter().all(Option::is_none) {
        return Err(AiError::BadAnswer);
    }
    Ok(values)
}

/// Every picture of every product, labelled with the product's number.
fn product_parts(products: &[&[String]]) -> Vec<Part> {
    products
        .iter()
        .enumerate()
        .flat_map(|(i, pictures)| parts(&format!("Product {}", i + 1), pictures))
        .collect()
}

fn reading_of(lettering: Lettering) -> String {
    format!(
        "{}{SUBJECT_MARK}{}",
        lettering.text.replace(SUBJECT_MARK, " "),
        lettering.subject
    )
}

/// Separates the lettering from the subject keywords in a saved reading.
const SUBJECT_MARK: &str = "\n#";

pub(super) fn lettering_of(reading: &str) -> &str {
    reading.split(SUBJECT_MARK).next().unwrap_or_default()
}

fn subject_of(reading: &str) -> &str {
    reading.split_once(SUBJECT_MARK).map_or("", |(_, s)| s)
}

pub struct Vilao {
    client: reqwest::Client,
    key: String,
    pub(super) model: String,
    /// Tokens billed to this client so far.
    input_tokens: AtomicU64,
    output_tokens: AtomicU64,
}

/// The JSON object inside an answer; models often wrap it in prose or a code block.
fn json_object<T: DeserializeOwned>(content: &str) -> Result<T, AiError> {
    let start = content.find('{').ok_or(AiError::BadAnswer)?;
    let end = content.rfind('}').ok_or(AiError::BadAnswer)?;
    let object = content.get(start..=end).ok_or(AiError::BadAnswer)?;
    serde_json::from_str(object).map_err(|_| AiError::BadAnswer)
}

/// A picture in a question, with the words that introduce it.
pub type Part = (String, String);

fn chat_body(model: &str, prompt: &str, parts: &[Part]) -> serde_json::Value {
    let mut content = vec![json!({ "type": "text", "text": prompt })];
    for (label, image) in parts {
        content.push(json!({ "type": "text", "text": label }));
        content.push(json!({
            "type": "image_url",
            "image_url": { "url": format!("data:image/jpeg;base64,{image}") },
        }));
    }
    json!({
        "model": model,
        "stream": false,
        "temperature": 0,
        "messages": [{ "role": "user", "content": content }],
    })
}

fn parts(label: &str, images: &[String]) -> Vec<Part> {
    images
        .iter()
        .map(|image| (label.to_string(), image.clone()))
        .collect()
}

impl Vilao {
    pub fn new(key: String, model: &str) -> AppResult<Self> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(Self {
            client,
            key,
            model: model.to_string(),
            input_tokens: AtomicU64::new(0),
            output_tokens: AtomicU64::new(0),
        })
    }

    pub(super) fn model_name(&self) -> &str {
        &self.model
    }

    /// `(input, output)` tokens ViLao reported for the answers so far.
    pub fn tokens(&self) -> (u64, u64) {
        (
            self.input_tokens.load(Ordering::Relaxed),
            self.output_tokens.load(Ordering::Relaxed),
        )
    }

    /// With the key saved in Settings.
    pub fn from_store(secrets: &dyn SecretStore, model: &str) -> Result<Self, IndexError> {
        let key = secrets.get(KEY_SECRET)?.ok_or(AiError::MissingKey)?;
        Ok(Self::new(key, model)?)
    }

    /// Sends the request, asking again when ViLao is busy.
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, AiError> {
        let request = request.bearer_auth(&self.key);
        let mut delays = RETRY_DELAYS.iter();
        loop {
            let attempt = request.try_clone().ok_or(AiError::Unavailable)?;
            let response = attempt.send().await.map_err(|_| AiError::Unavailable)?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            let busy = status.as_u16() == 429 || status.is_server_error();
            if let Some(delay) = delays.next().filter(|_| busy) {
                tokio::time::sleep(*delay).await;
                continue;
            }
            return Err(match status.as_u16() {
                401 => AiError::Unauthorized,
                402 => AiError::NoBalance,
                403 => AiError::NotSubscribed,
                _ => AiError::Rejected(self.message(response).await),
            });
        }
    }

    async fn message(&self, response: reqwest::Response) -> String {
        #[derive(Deserialize)]
        struct Body {
            error: Detail,
        }
        #[derive(Deserialize)]
        struct Detail {
            message: String,
        }
        let status = response.status();
        let message = response
            .json::<Body>()
            .await
            .map(|b| b.error.message)
            .unwrap_or_else(|_| status.to_string());
        message
            .replace(&self.key, "***")
            .chars()
            .take(200)
            .collect()
    }

    /// Models ViLao offers to this key.
    pub async fn models(&self) -> Result<Vec<String>, AiError> {
        #[derive(Deserialize)]
        struct Models {
            data: Vec<Model>,
        }
        #[derive(Deserialize)]
        struct Model {
            id: String,
        }
        let request = self
            .client
            .get(format!("{BASE_URL}/models"))
            .timeout(LIST_TIMEOUT);
        let models: Models = self
            .send(request)
            .await?
            .json()
            .await
            .map_err(|_| AiError::BadAnswer)?;
        Ok(models.data.into_iter().map(|m| m.id).collect())
    }

    async fn chat<T: DeserializeOwned>(&self, prompt: &str, parts: &[Part]) -> Result<T, AiError> {
        #[derive(Deserialize)]
        struct Reply {
            choices: Vec<Choice>,
            usage: Option<Usage>,
        }
        #[derive(Deserialize)]
        struct Usage {
            #[serde(default)]
            prompt_tokens: u64,
            #[serde(default)]
            completion_tokens: u64,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: Message,
        }
        #[derive(Deserialize)]
        struct Message {
            content: Option<String>,
        }
        let request = self
            .client
            .post(format!("{BASE_URL}/chat/completions"))
            .timeout(CHAT_TIMEOUT)
            .json(&chat_body(&self.model, prompt, parts));
        let reply: Reply = self
            .send(request)
            .await?
            .json()
            .await
            .map_err(|_| AiError::BadAnswer)?;
        if let Some(usage) = &reply.usage {
            self.input_tokens
                .fetch_add(usage.prompt_tokens, Ordering::Relaxed);
            self.output_tokens
                .fetch_add(usage.completion_tokens, Ordering::Relaxed);
        }
        let content = reply
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or(AiError::BadAnswer)?;
        json_object(&content)
    }

    /// The OrderID row of several packaging photos in one question. A photo the answer skips or
    /// numbers twice is `None`.
    pub async fn order_codes(&self, images: &[String]) -> Result<Vec<Option<LabelRead>>, AiError> {
        let pictures: Vec<Part> = images
            .iter()
            .enumerate()
            .map(|(i, image)| (format!("Photo {}", i + 1), image.clone()))
            .collect();
        let answer: Products<LabelRead> = self.chat(ORDER_CODE_PROMPT, &pictures).await?;
        per_product(answer, images.len())
    }

    /// Every character of one picture.
    pub async fn transcribe(&self, image: &str) -> Result<String, AiError> {
        #[derive(Deserialize)]
        struct Text {
            #[serde(default)]
            text: String,
        }
        let images = [image.to_string()];
        let answer: Text = self
            .chat(TRANSCRIBE_PROMPT, &parts("Picture", &images))
            .await?;
        Ok(answer.text)
    }

    /// The lettering of the pictures, then keywords of what is drawn, as one saved reading.
    pub async fn read(&self, images: &[String]) -> Result<String, AiError> {
        let lettering: Lettering = self.chat(READ_PROMPT, &parts("Picture", images)).await?;
        Ok(reading_of(lettering))
    }

    /// One question reading several products, each given as its own pictures.
    pub async fn read_products(
        &self,
        products: &[&[String]],
    ) -> Result<Vec<Option<String>>, AiError> {
        let answer: Products<Lettering> = self
            .chat(READ_BATCH_PROMPT, &product_parts(products))
            .await?;
        Ok(per_product(answer, products.len())?
            .into_iter()
            .map(|l| l.map(reading_of))
            .collect())
    }

    /// One question: which of these designs, if any, each product was made from.
    pub async fn pick(
        &self,
        designs: &[String],
        products: &[&[String]],
    ) -> Result<Vec<Option<Pick>>, AiError> {
        let mut question: Vec<Part> = designs
            .iter()
            .enumerate()
            .map(|(i, image)| (format!("Design {}", i + 1), image.clone()))
            .collect();
        question.extend(product_parts(products));
        let answer: Products<Pick> = self.chat(PICK_PROMPT, &question).await?;
        let mut picks = per_product(answer, products.len())?;
        for slot in &mut picks {
            if slot.as_ref().is_some_and(|p| p.choice > designs.len()) {
                *slot = None;
            }
            if let Some(pick) = slot {
                // Some models answer in percent.
                if pick.confidence > 1.0 {
                    pick.confidence /= 100.0;
                }
                pick.confidence = pick.confidence.clamp(0.0, 1.0);
            }
        }
        if picks.iter().all(Option::is_none) {
            return Err(AiError::BadAnswer);
        }
        Ok(picks)
    }
}

/// The picture as a base64 JPEG no larger than the model needs.
pub fn encode(image: &DynamicImage) -> Result<String, AiError> {
    encode_within(image, SIDE)
}

pub fn encode_within(image: &DynamicImage, side: u32) -> Result<String, AiError> {
    let small = if image.width() > side || image.height() > side {
        image.thumbnail(side, side).to_rgb8()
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

    /// An artwork without lettering is read too, as an empty text.
    pub fn artwork_read(&self, sha: &str) -> bool {
        self.reads.contains_key(&art_key(sha))
    }

    pub fn media_read(&self, media_id: &str) -> bool {
        self.reads.contains_key(&media_key(media_id))
    }

    pub fn media_text(&self, media_id: &str) -> &str {
        self.reads
            .get(&media_key(media_id))
            .map_or("", |r| lettering_of(r))
    }

    pub fn artwork_text(&self, sha: &str) -> &str {
        self.reads
            .get(&art_key(sha))
            .map_or("", |r| lettering_of(r))
    }
}

pub(super) fn art_key(sha: &str) -> String {
    format!("art:{sha}")
}

pub(super) fn media_key(id: &str) -> String {
    format!("media:{id}")
}

/// `None` turns the AI off and keeps the answers. Another model starts over: what the others said
/// is dropped.
pub async fn set_active(db: &SqlitePool, model: Option<&str>) -> AppResult<()> {
    // Pairs are saved only under the model in use, so another model's mean a switch. The check
    // keeps a plain restart from dropping what the review model has read.
    let switched: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ai_pairs WHERE model <> ?1)
             OR EXISTS(SELECT 1 FROM ai_state WHERE id = 1 AND model <> ?1)",
    )
    .bind(model)
    .fetch_one(db)
    .await?;
    if let Some(model) = model.filter(|_| switched) {
        for statement in [
            "DELETE FROM ai_pairs WHERE model <> ?",
            "DELETE FROM ai_reads WHERE model <> ?",
        ] {
            sqlx::query(statement).bind(model).execute(db).await?;
        }
    }
    sqlx::query(
        "INSERT INTO ai_state(id, model) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET model = ?1",
    )
    .bind(model)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn reads(db: &SqlitePool, model: &str) -> AppResult<HashMap<String, String>> {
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

pub(super) async fn save_read(
    db: &SqlitePool,
    key: &str,
    model: &str,
    text: &str,
) -> AppResult<()> {
    sqlx::query("INSERT OR REPLACE INTO ai_reads(key, model, text) VALUES (?, ?, ?)")
        .bind(key)
        .bind(model)
        .bind(text)
        .execute(db)
        .await?;
    Ok(())
}

pub(super) async fn artwork_picture(cache: &Path, sha: &str, side: u32) -> Option<String> {
    let full = sync::full_artwork_path(cache, sha);
    let path = if full.is_file() {
        full
    } else {
        sync::thumb_path(cache, sha)
    };
    let bytes = tokio::fs::read(path).await.ok()?;
    encode_within(&image::load_from_memory(&bytes).ok()?, side).ok()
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

/// A media waiting to be asked about.
struct Waiting<'a> {
    id: String,
    pictures: Vec<String>,
    /// Designs it may still be matched to: not rejected for it and not answered yet.
    open: HashSet<&'a str>,
    wanted: Vec<&'a store::Reference>,
}

/// Splits media into questions, keeping their order: at most `limit` pictures, and
/// every design each media needs among at most `MAX_DESIGNS`. Each item is (pictures, designs).
fn batches(items: &[(usize, Vec<&str>)], limit: usize) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut pictures = 0;
    let mut designs: HashSet<&str> = HashSet::new();
    for (index, (count, needed)) in items.iter().enumerate() {
        let added = needed.iter().filter(|d| !designs.contains(**d)).count();
        if index > start && (pictures + count > limit || designs.len() + added > MAX_DESIGNS) {
            out.push(start..index);
            start = index;
            pictures = 0;
            designs.clear();
        }
        pictures += count;
        designs.extend(needed.iter().copied());
    }
    if start < items.len() {
        out.push(start..items.len());
    }
    out
}

struct Run<'a> {
    db: &'a SqlitePool,
    cache: &'a Path,
    ai: &'a Vilao,
    /// Set for automatic upload, which compares the names on the product with the artwork.
    verify_names: bool,
    known: HashMap<String, String>,
    /// Sure matches as (artwork, media), to offer the same design to a product that looks alike.
    sure: Vec<(String, String)>,
    answered: usize,
    failed: usize,
}

impl Run<'_> {
    fn unusable(&self) -> bool {
        self.answered == 0 && self.failed >= MAX_UNUSABLE_ANSWERS
    }

    /// Reads what is given as (key, pictures), `PARALLEL` questions at once. Media share a
    /// question; an artwork gets its own, because models asked about many designs at once have
    /// answered under the wrong numbers, and every later name check rests on these. One left out
    /// of an answer is not saved and is read again on the next run.
    async fn read_all(&mut self, items: &[(String, &[String])]) -> Result<(), IndexError> {
        let ai = self.ai;
        let art = art_key("");
        let sizes: Vec<(usize, Vec<&str>)> = items
            .iter()
            .map(|(key, pictures)| {
                // A full question by itself.
                let alone = key.starts_with(&art);
                let count = if alone {
                    MAX_READ_PICTURES
                } else {
                    pictures.len()
                };
                (count, Vec::new())
            })
            .collect();
        let questions: Vec<&[(String, &[String])]> = batches(&sizes, MAX_READ_PICTURES)
            .into_iter()
            .filter_map(|range| items.get(range))
            .collect();
        for group in questions.chunks(PARALLEL) {
            let answers = join_all(group.iter().map(|question| async move {
                let pictures: Vec<&[String]> = question.iter().map(|i| i.1).collect();
                ai.read_products(&pictures).await
            }))
            .await;
            // Everything that was paid for is saved before an error ends the run.
            let mut fatal = None;
            for (question, answer) in group.iter().zip(answers) {
                match answer {
                    Ok(readings) => {
                        for ((key, _), reading) in question.iter().zip(readings) {
                            let Some(reading) = reading else {
                                self.failed += 1;
                                continue;
                            };
                            save_read(self.db, key, ai.model.as_str(), &reading).await?;
                            self.known.insert(key.clone(), reading);
                            self.answered += 1;
                        }
                    }
                    Err(AiError::BadAnswer) => self.failed += 1,
                    Err(error) => fatal = Some(error),
                }
            }
            if let Some(error) = fatal {
                return Err(error.into());
            }
            if self.unusable() {
                return Err(AiError::BadAnswer.into());
            }
        }
        Ok(())
    }

    fn lettered(&self, wanted: &[&store::Reference]) -> bool {
        wanted.iter().any(|r| {
            self.known
                .get(&art_key(&r.sha256))
                .is_some_and(|reading| !lettering_of(reading).trim().is_empty())
        })
    }

    /// Reads the media that need it, then asks which design each was made from.
    async fn ask<'r>(&mut self, window: &[Waiting<'r>]) -> Result<(), IndexError> {
        if window.is_empty() || self.unusable() {
            return Ok(());
        }
        let ai = self.ai;
        let model = ai.model.as_str();
        // With few designs they all go into the question, so a reading is only needed to compare
        // the lettering.
        let unread: Vec<(String, &[String])> = window
            .iter()
            .filter(|w| {
                (w.wanted.len() > SHORTLIST || (self.verify_names && self.lettered(&w.wanted)))
                    && !self.known.contains_key(&media_key(&w.id))
            })
            .map(|w| (media_key(&w.id), w.pictures.as_slice()))
            .collect();
        self.read_all(&unread).await?;

        let mut asked = Vec::new();
        let mut needs = Vec::new();
        for waiting in window {
            let reading = self.known.get(&media_key(&waiting.id));
            if waiting.wanted.len() > SHORTLIST && reading.is_none() {
                continue;
            }
            let shas: Vec<&str> = shortlist(
                &waiting.wanted,
                &self.known,
                &self.sure,
                reading.map_or("", String::as_str),
            )
            .into_iter()
            .filter(|sha| waiting.open.contains(sha))
            .collect();
            if shas.is_empty() {
                continue;
            }
            needs.push((waiting.pictures.len(), shas));
            asked.push(waiting);
        }

        let mut questions = Vec::new();
        for range in batches(&needs, MAX_PICTURES) {
            let (Some(media), Some(needed)) = (asked.get(range.clone()), needs.get(range)) else {
                continue;
            };
            let mut offered: Vec<&str> = Vec::new();
            let mut designs = Vec::new();
            for sha in needed.iter().flat_map(|(_, shas)| shas) {
                if offered.contains(sha) {
                    continue;
                }
                if let Some(artwork) = artwork_picture(self.cache, sha, SIDE).await {
                    offered.push(sha);
                    designs.push(artwork);
                }
            }
            if !designs.is_empty() {
                questions.push((media, offered, designs));
            }
        }

        for group in questions.chunks(PARALLEL) {
            let answers = join_all(group.iter().map(|(media, _, designs)| async move {
                let products: Vec<&[String]> =
                    media.iter().map(|w| w.pictures.as_slice()).collect();
                let started = Instant::now();
                let picks = ai.pick(designs, &products).await;
                (picks, started.elapsed())
            }))
            .await;
            let mut fatal = None;
            for ((media, offered, _), (picks, elapsed)) in group.iter().zip(answers) {
                let picks = match picks {
                    Ok(picks) => picks,
                    Err(AiError::BadAnswer) => {
                        self.failed += 1;
                        continue;
                    }
                    Err(error) => {
                        fatal = Some(error);
                        continue;
                    }
                };
                let elapsed = i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX);
                let mut tx = self.db.begin().await?;
                for (waiting, pick) in media.iter().zip(picks) {
                    let Some(pick) = pick else {
                        self.failed += 1;
                        continue;
                    };
                    self.answered += 1;
                    for (position, sha) in offered.iter().enumerate() {
                        if !waiting.open.contains(sha) {
                            continue;
                        }
                        let matched = pick.choice == position + 1;
                        if matched && pick.confidence >= AUTO_CONFIDENCE {
                            self.sure.push(((*sha).to_string(), waiting.id.clone()));
                        }
                        sqlx::query(
                            "INSERT OR REPLACE INTO ai_pairs
                               (sha256, media_id, model, matched, confidence, reason, elapsed_ms)
                             VALUES (?, ?, ?, ?, ?, ?, ?)",
                        )
                        .bind(sha)
                        .bind(&waiting.id)
                        .bind(model)
                        .bind(matched)
                        .bind(if matched { pick.confidence } else { 0.0 })
                        .bind(&pick.reason)
                        .bind(elapsed)
                        .execute(&mut *tx)
                        .await?;
                    }
                }
                tx.commit().await?;
            }
            if let Some(error) = fatal {
                return Err(error.into());
            }
        }
        Ok(())
    }
}

/// The pictures of a media file as they are sent; none when it cannot be decoded. One frame stands
/// for a video: it is enough to recognise the product and costs half.
async fn asked_pictures(path: &Path, mime: &str) -> Result<Vec<String>, IndexError> {
    let images = if mime.starts_with("video/") {
        frames::video_still(path).await.map(|frame| vec![frame])
    } else {
        frames::media_images(path, mime).await
    };
    let Ok(images) = images else {
        return Ok(Vec::new());
    };
    Ok(images.iter().map(encode).collect::<Result<Vec<_>, _>>()?)
}

/// Reads keys that have their pictures ready.
async fn read_artworks(
    run: &mut Run<'_>,
    artworks: &[(String, Vec<String>)],
) -> Result<(), IndexError> {
    let items: Vec<(String, &[String])> = artworks
        .iter()
        .map(|(key, pictures)| (key.clone(), pictures.as_slice()))
        .collect();
    run.read_all(&items).await
}

type Done = HashSet<(String, String)>;

/// The designs a media may belong to, and which of them it was not asked about.
fn designs_for<'a>(
    references: &'a [store::Reference],
    item: &store::MediaItem,
    done: &Done,
) -> (Vec<&'a store::Reference>, HashSet<&'a str>) {
    let wanted: Vec<_> = references
        .iter()
        .filter(|r| {
            r.orders
                .iter()
                .any(|o| !item.rejected.contains(&o.sub_barcode))
        })
        .collect();
    let open = wanted
        .iter()
        .map(|r| r.sha256.as_str())
        .filter(|sha| !done.contains(&((*sha).to_string(), item.info.id.clone())))
        .collect();
    (wanted, open)
}

/// Whether nothing is left to ask, judging by the readings there are.
fn asked_before(
    wanted: &[&store::Reference],
    open: &HashSet<&str>,
    known: &HashMap<String, String>,
    sure: &[(String, String)],
    id: &str,
) -> bool {
    let reading = known.get(&media_key(id));
    open.is_empty()
        || ((wanted.len() <= SHORTLIST || reading.is_some())
            && !shortlist(wanted, known, sure, reading.map_or("", String::as_str))
                .iter()
                .any(|sha| open.contains(sha)))
}

/// Reads and matches what the active model has not seen yet, once enough media wait for it (see
/// `waiting`). Every answer is saved at once, so an
/// interrupted run continues where it stopped. Media are asked about several at a time, in the order
/// they were sent so that an album stays together, and each gets its own answer.
pub async fn index(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    ai: &Vilao,
    verify_names: bool,
    progress: impl Fn(u8),
) -> Result<(), IndexError> {
    let model = ai.model.as_str();
    let references = store::references(db).await?;
    let mut media: Vec<_> = store::media_items(db)
        .await?
        .into_iter()
        .filter(|m| m.info.confirmed_sub_barcode.is_none())
        .collect();
    let files: HashMap<String, (String, String, i64, i64)> =
        sqlx::query_as::<_, (String, String, String, i64, i64)>(
            "SELECT id, local_file_path, mime_type, chat_id, message_id FROM telegram_media
             WHERE download_status = 'completed' AND local_file_path IS NOT NULL",
        )
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|(id, path, mime, chat, message)| (id, (path, mime, chat, message)))
        .collect();
    media.sort_by_key(|m| files.get(&m.info.id).map(|f| (f.2, f.3)));
    let done: Done = sqlx::query_as("SELECT sha256, media_id FROM ai_pairs WHERE model = ?")
        .bind(model)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect();
    let total = (references.len() + media.len()).max(1);
    let mut step = 0;
    let mut run = Run {
        db,
        cache,
        ai,
        verify_names,
        known: reads(db, model).await?,
        sure: sqlx::query_as(
            "SELECT sha256, media_id FROM ai_pairs
             WHERE model = ? AND matched = 1 AND confidence >= ?",
        )
        .bind(model)
        .bind(AUTO_CONFIDENCE)
        .fetch_all(db)
        .await?,
        answered: 0,
        failed: 0,
    };

    // A sure match is only assigned once both sides are read (see `identity_verified`). Such a pair
    // is not asked about again, so a reading that is gone has to be fetched here.
    if verify_names {
        let mut unread = Vec::new();
        for item in &media {
            let shas: Vec<&String> = run
                .sure
                .iter()
                .filter(|(_, id)| *id == item.info.id)
                .map(|(sha, _)| sha)
                .collect();
            if shas.is_empty() {
                continue;
            }
            for sha in shas {
                let key = art_key(sha);
                if run.known.contains_key(&key) || unread.iter().any(|(k, _)| *k == key) {
                    continue;
                }
                if let Some(picture) = artwork_picture(cache, sha, SIDE).await {
                    unread.push((key, vec![picture]));
                }
            }
            let key = media_key(&item.info.id);
            let Some((relative, mime, ..)) = files.get(&item.info.id) else {
                continue;
            };
            if run.known.contains_key(&key) {
                continue;
            }
            let Ok(path) = crate::storage::safe_join(media_dir, relative) else {
                continue;
            };
            let pictures = asked_pictures(&path, mime).await?;
            if !pictures.is_empty() {
                unread.push((key, pictures));
            }
        }
        for some in unread.chunks(MAX_READ_PICTURES * PARALLEL) {
            read_artworks(&mut run, some).await?;
        }
    }

    // An unread design may turn out to be the one, so media open to it still wait.
    let pending = media
        .iter()
        .filter(|item| files.contains_key(&item.info.id))
        .filter(|item| {
            let (wanted, open) = designs_for(&references, item, &done);
            !asked_before(&wanted, &open, &run.known, &run.sure, &item.info.id)
                || open
                    .iter()
                    .any(|sha| !run.known.contains_key(&art_key(sha)))
        })
        .count();
    if !waiting::ready(db, pending).await? {
        progress(100);
        return Ok(());
    }

    let mut unread = Vec::new();
    for reference in &references {
        progress((step * 100 / total) as u8);
        step += 1;
        let key = art_key(&reference.sha256);
        if run.known.contains_key(&key) {
            continue;
        }
        let Some(picture) = artwork_picture(cache, &reference.sha256, SIDE).await else {
            continue;
        };
        unread.push((key, vec![picture]));
        if unread.len() == MAX_READ_PICTURES * PARALLEL {
            read_artworks(&mut run, &unread).await?;
            unread.clear();
        }
    }
    read_artworks(&mut run, &unread).await?;

    let mut window: Vec<Waiting> = Vec::new();
    let mut held = 0;
    for item in &media {
        if run.unusable() {
            break;
        }
        progress((step * 100 / total) as u8);
        step += 1;
        let id = &item.info.id;
        let Some((relative, mime, ..)) = files.get(id) else {
            continue;
        };
        let (wanted, open) = designs_for(&references, item, &done);
        // Nothing left to ask: do not decode the file again.
        if asked_before(&wanted, &open, &run.known, &run.sure, id) {
            continue;
        }
        let Ok(path) = crate::storage::safe_join(media_dir, relative) else {
            continue;
        };
        let pictures = asked_pictures(&path, mime).await?;
        if pictures.is_empty() {
            continue;
        }
        if held + pictures.len() > MAX_PICTURES * PARALLEL {
            run.ask(&window).await?;
            window.clear();
            held = 0;
        }
        held += pictures.len();
        window.push(Waiting {
            id: id.clone(),
            pictures,
            open,
            wanted,
        });
    }
    run.ask(&window).await?;
    progress(100);
    // A model that never answers usefully (for example one without vision) must be reported.
    if run.answered == 0 && run.failed > 0 {
        return Err(AiError::BadAnswer.into());
    }
    // A run that failed keeps its wait, so the next one does not wait again.
    waiting::clear(db).await?;
    Ok(())
}

/// Whether two products were described in the same words: same lettering and nearly the same
/// subject keywords, such as the photo and the video of one item.
fn alike(reading: &str, other: &str) -> bool {
    let own = shared_words(subject_of(reading), subject_of(reading)).len();
    let shared = shared_words(subject_of(reading), subject_of(other)).len();
    shared >= 3
        && shared * 4 >= own * 3
        && same_lettering(lettering_of(reading), lettering_of(other))
}

/// The artwork pictures worth showing the model: those a look-alike product was surely made from,
/// then most shared lettering, then most shared subject keywords.
fn shortlist<'a>(
    references: &[&'a store::Reference],
    known: &HashMap<String, String>,
    sure: &[(String, String)],
    media_reading: &str,
) -> Vec<&'a str> {
    let twins: HashSet<&str> = sure
        .iter()
        .filter(|(_, id)| {
            known
                .get(&media_key(id))
                .is_some_and(|other| alike(media_reading, other))
        })
        .map(|(sha, _)| sha.as_str())
        .collect();
    let mut scored: Vec<(bool, usize, usize, &str)> = references
        .iter()
        .map(|r| {
            let reading = known.get(&art_key(&r.sha256)).map_or("", String::as_str);
            let lettering = shared_words(lettering_of(reading), lettering_of(media_reading))
                .iter()
                .map(|w| w.chars().count())
                .sum();
            let subject = shared_words(subject_of(reading), subject_of(media_reading)).len();
            let twin = twins.contains(r.sha256.as_str());
            (twin, lettering, subject, r.sha256.as_str())
        })
        .collect();
    scored.sort_by(|a, b| (b.0, b.1, b.2).cmp(&(a.0, a.1, a.2)));
    scored.truncate(SHORTLIST);
    scored.into_iter().map(|(.., sha)| sha).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_is_offered_the_design_of_its_photo() {
        let photo = "\n#guns, clock, firearms, circular layout";
        assert!(alike("\n#guns, firearms, clock, circle", photo));
        assert!(!alike("\n#rocket, clock, orbit, circle", photo));
        assert!(!alike("MATT\n#guns, firearms, clock", photo));
    }

    #[test]
    fn takes_the_json_out_of_a_wrapped_answer() {
        let pick: Pick = json_object(
            "Here:\n```json\n{\"choice\":0,\"confidence\":0.2,\"reason\":\"khác tên\"}\n```",
        )
        .unwrap();
        assert_eq!(pick.choice, 0);
        assert!(json_object::<Pick>("không biết").is_err());
        assert!(json_object::<Pick>("} {").is_err());
    }

    #[test]
    fn gives_each_product_its_own_answer() {
        let answer: Products<Pick> = json_object(
            r#"{"products":[{"product":2,"choice":1},{"product":1,"choice":3},
                {"product":3,"choice":1},{"product":3,"choice":2},{"product":9,"choice":1}]}"#,
        )
        .unwrap();
        let picks = per_product(answer, 4).unwrap();
        let choices: Vec<_> = picks.iter().map(|p| p.as_ref().map(|p| p.choice)).collect();
        // Product 3 was answered twice and product 4 not at all.
        assert_eq!(choices, [Some(3), Some(1), None, None]);
    }

    #[test]
    fn fills_questions_up_to_the_limits() {
        let same = |pictures| (pictures, vec!["a"]);
        assert_eq!(batches(&[same(12), same(8), same(1)], 20), [0..2, 2..3]);
        let many: Vec<(usize, Vec<&str>)> = vec![
            (1, vec!["a", "b", "c", "d", "e", "f"]),
            (
                1,
                vec!["a", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p"],
            ),
            (1, vec!["q"]),
        ];
        assert_eq!(batches(&many, 20), [0..2, 2..3]);
        assert!(batches(&[], 20).is_empty());
    }

    #[test]
    fn sends_pictures_as_data_urls() {
        let body = chat_body("m", "p", &parts("Design 1", &["AAAA".to_string()]));
        assert_eq!(
            body["messages"][0]["content"][2]["image_url"]["url"],
            "data:image/jpeg;base64,AAAA"
        );
    }

    #[test]
    fn keeps_lettering_apart_from_subject_keywords() {
        let reading = format!("Mason 2020{SUBJECT_MARK}dinosaur panels");
        assert_eq!(lettering_of(&reading), "Mason 2020");
        assert_eq!(subject_of(&reading), "dinosaur panels");
        assert_eq!(subject_of("Mason"), "");
    }
}
