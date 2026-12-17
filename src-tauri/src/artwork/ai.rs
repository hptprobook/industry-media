//! Matching with a vision model bought through ViLao (an OpenAI-compatible API). It is the only
//! recognition of artwork and product pictures: this computer downloads, resizes and cuts frames.
//! Answers are suggestions; automatic upload only takes the sure ones (see `matching`). Order
//! pictures leave the computer and every request costs money, so answers are cached per model.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use futures_util::future::join_all;
use image::DynamicImage;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use super::matching::AUTO_CONFIDENCE;
use super::{describe, store, sync, text_match, waiting};
use crate::core::{AppError, AppResult};
use crate::security::SecretStore;

/// Longest side sent to the model.
pub(crate) const SIDE: u32 = 1024;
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
/// Designs offered in one question; a media with more is asked in several. Kept low: with
/// sixteen, the model has described one design and answered with the number of another.
pub const MAX_DESIGNS: usize = 8;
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

/// How a product is compared with a design, shared by the question that picks a design and the one
/// that checks the pick. A macro, so that both prompts stay one string literal.
macro_rules! same_design_rules {
    () => {
        "Names, dates and numbers must be \
identical: the same template with another name is NOT a match. The artwork, its layout and its \
figures must also agree. Sharing a theme or a few objects is NOT enough: compare the complete \
composition, object shapes, relative positions and every design inscription on both sides. \
On artwork sheets, ignore production annotations: dimensions and units (9,5 in, 10in, inches, \
cm, mm), measurement lines/arrows, fire-roasting processing notes, colour swatches, colour-guide \
labels and paint codes (GY24, TDP141, RAL codes, hex colours). Do not require those annotations \
on the finished product or count them as missing/added design elements. This exception applies \
only to production annotations, never to actual design lettering, names, dates or slogans. \
Hardware added in production is not part of the design either: clock hands and the clock \
movement, wind-chime bells, strikers and chimes, stakes or posts that hold a sign in the ground, \
hanging chains, rings, ropes, hooks, screws, brackets, LED strips and wiring, the tabs or holes \
they attach to, and stands or bases, also when the artwork sheet draws a base or stand apart \
from the design. A product photographed with or without them still matches; never count them as \
missing, added or different. The numerals of a clock face are part of the clock, not lettering. \
A design sheet may show several copies of one design side by side, each with another name, for an \
order of several pieces: a product that agrees with any one copy matches, and a photo may show one \
or several of those copies. \
The black band with a white number at the top of a design picture only labels it; it is not part \
of the design. Read stylized names letter by letter; do not assume two different names are equal \
or replace an unfamiliar name with a familiar one. A name that cannot be verified is not a match. \
Reject any missing or added major element, such as a whole clock face, or any missing, added or \
changed name or phrase. For example, a house/keys/SOLD clock design does NOT match a house/keys/SOLD nameplate \
with JAMIE SERHANT and no clock. But a wind-chime design whose small charms are drawn without \
bells DOES match a product with bells hanging under those charms, and a clock face drawn without \
hands DOES match a clock with hands: hardware never decides. A photo may show only part of the \
product, such as a close-up of its lettering or of one figure: it matches when everything visible \
agrees with the design; never reject it for what lies outside the frame. When the pictures agree in every figure and detail and one name \
differs only by a letter that the lettering style can explain, it is the same design; give both \
spellings in the reason. A single crest initial repeating the same complete name is allowed; it \
never excuses a different or incomplete name. Ignore the background, lighting, angle and material \
colour. "
    };
}

const PICK_PROMPT: &str = concat!(
    "Each picture labelled \"Design N\" is the print design of a different custom order, and N is \
also printed in white in the black band at the top of that picture. Each picture labelled \
\"Product N\" shows a finished product; pictures with the same number show the same product, and \
different numbers may be made from different designs. For every product number, judged on its \
own, decide which design it was made from. Before answering, read the number printed on the \
design you chose: \"choice\" must be that number, and the reason must start with \"Design N:\" \
using the same number. ",
    same_design_rules!(),
    "Use choice 0 when no design fits or when unsure. Answer with only a JSON object \
{\"products\": [{\"product\": integer, \"choice\": design number, \"confidence\": number from 0 \
to 1, \"reason\": text in Vietnamese of at most 60 words naming the figures, details and layout \
that agree, the lettering read on the design and on the product, and every difference; with \
choice 0 name the closest design and what differs}]} with one entry per product number."
);

/// Asked about every pick, with only the chosen design beside the product: a model shown many
/// designs has described one and answered with the number of another.
const CONFIRM_PROMPT: &str = concat!(
    "The picture labelled \"Design\" is the print design of a custom order. The pictures labelled \
\"Product\" show one finished product. Decide whether the product was made from this design. ",
    same_design_rules!(),
    "When unsure, answer false. Answer with only a JSON object {\"same\": boolean, \"confidence\": \
number from 0 to 1, \"reason\": text in Vietnamese of at most 60 words naming what agrees and \
every difference}."
);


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
    reading(&lettering.text, &lettering.subject)
}

/// A saved reading: the lettering, then the subject keywords.
pub(super) fn reading(text: &str, subject: &str) -> String {
    format!("{}{SUBJECT_MARK}{subject}", text.replace(SUBJECT_MARK, " "))
}

/// Separates the lettering from the subject keywords in a saved reading.
const SUBJECT_MARK: &str = "\n#";

pub(super) fn lettering_of(reading: &str) -> &str {
    reading.split(SUBJECT_MARK).next().unwrap_or_default()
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
pub(super) fn json_object<T: DeserializeOwned>(content: &str) -> Result<T, AiError> {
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

    pub(super) async fn chat<T: DeserializeOwned>(
        &self,
        prompt: &str,
        parts: &[Part],
    ) -> Result<T, AiError> {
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

    /// Which of these designs, if any, each product was made from: one question with every
    /// design numbered on its picture, then a question per pick with only that design, so a number
    /// given for the wrong picture is not taken (see `confirmed`).
    pub async fn pick(
        &self,
        designs: &[String],
        products: &[&[String]],
    ) -> Result<Vec<Option<Pick>>, AiError> {
        let designs: Vec<String> = designs
            .iter()
            .enumerate()
            .map(|(i, image)| numbered(image, i + 1))
            .collect();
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
                pick.confidence = unit(pick.confidence);
            }
        }
        if picks.iter().all(Option::is_none) {
            return Err(AiError::BadAnswer);
        }
        let mut checked = Vec::with_capacity(picks.len());
        let asked: Vec<_> = products.iter().zip(picks).collect();
        for group in asked.chunks(PARALLEL) {
            let answers = join_all(group.iter().map(|(pictures, pick)| {
                let designs = &designs;
                async move {
                    match pick {
                        Some(pick) => self.confirmed(designs, pictures, pick.clone()).await,
                        None => Ok(None),
                    }
                }
            }))
            .await;
            for answer in answers {
                checked.push(answer?);
            }
        }
        if checked.iter().all(Option::is_none) {
            return Err(AiError::BadAnswer);
        }
        Ok(checked)
    }

    /// The pick once it has been asked about with only its design, and with the design its reason
    /// names when that differs: the first one the check accepts, or choice 0 when none is. `None`
    /// when a check had no usable answer, so the product is asked about again.
    async fn confirmed(
        &self,
        designs: &[String],
        pictures: &[String],
        pick: Pick,
    ) -> Result<Option<Pick>, AiError> {
        if pick.choice == 0 {
            return Ok(Some(pick));
        }
        let mut candidates = vec![pick.choice];
        if let Some(named) = named_design(&pick.reason)
            .filter(|n| *n != pick.choice && (1..=designs.len()).contains(n))
        {
            candidates.push(named);
        }
        let mut refused = String::new();
        for choice in candidates {
            let Some(design) = designs.get(choice - 1) else {
                continue;
            };
            let check = match self.confirm(design, pictures, "").await {
                Ok(check) => check,
                Err(AiError::BadAnswer) => return Ok(None),
                Err(error) => return Err(error),
            };
            if check.same {
                let reason = if choice == pick.choice {
                    pick.reason
                } else {
                    format!("Design {choice}: {}", check.reason)
                };
                return Ok(Some(Pick {
                    choice,
                    confidence: pick.confidence.min(unit(check.confidence)),
                    reason,
                }));
            }
            refused = format!("Kiểm tra lại Design {choice} không khớp: {}", check.reason);
        }
        Ok(Some(Pick {
            choice: 0,
            confidence: 0.0,
            reason: refused,
        }))
    }

    /// Whether one product was made from one design; `hint` adds what is particular to its
    /// product line.
    pub(super) async fn confirm(
        &self,
        design: &str,
        pictures: &[String],
        hint: &str,
    ) -> Result<Check, AiError> {
        let mut question = vec![("Design".to_string(), design.to_string())];
        question.extend(parts("Product", pictures));
        // The note on the product line comes first: it says what the general rules let pass.
        let prompt = if hint.is_empty() {
            CONFIRM_PROMPT.to_string()
        } else {
            format!("{hint} These notes on the product line come before the rules below. {CONFIRM_PROMPT}")
        };
        self.chat(&prompt, &question).await
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct Check {
    pub same: bool,
    #[serde(default)]
    pub confidence: f32,
    #[serde(default)]
    pub reason: String,
}

/// A confidence from 0 to 1; some models answer in percent.
pub(super) fn unit(confidence: f32) -> f32 {
    let confidence = if confidence > 1.0 {
        confidence / 100.0
    } else {
        confidence
    };
    confidence.clamp(0.0, 1.0)
}

/// The design a reason starts by describing, as in "Design 11: ..." or "Khớp với Design 11".
fn named_design(reason: &str) -> Option<usize> {
    let at = reason.find("Design ")? + "Design ".len();
    let digits: String = reason[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Digits 0 to 9 on a 3 by 5 grid, one row per entry, high bit on the left.
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// The picture with a black band above it holding its number in white, drawn here rather than
/// with a font so nothing has to be bundled.
fn with_number(image: &DynamicImage, number: usize) -> image::RgbImage {
    let art = image.to_rgb8();
    let cell = (art.width().max(art.height()) / 100).max(6);
    let digits = number.to_string();
    let wide = cell * (1 + 4 * u32::try_from(digits.len()).unwrap_or(1));
    let band = cell * 7;
    let mut out = image::RgbImage::from_pixel(
        art.width().max(wide),
        art.height() + band,
        image::Rgb([0, 0, 0]),
    );
    image::imageops::replace(&mut out, &art, 0, i64::from(band));
    let mut left = cell;
    for digit in digits.bytes() {
        let rows = DIGITS[usize::from(digit - b'0')];
        for (row, bits) in (0u32..).zip(rows) {
            for column in 0..3u32 {
                if bits >> (2 - column) & 1 == 0 {
                    continue;
                }
                for y in 0..cell {
                    for x in 0..cell {
                        out.put_pixel(
                            left + column * cell + x,
                            cell + row * cell + y,
                            image::Rgb([255, 255, 255]),
                        );
                    }
                }
            }
        }
        left += cell * 4;
    }
    out
}

/// A design picture as sent, with its number drawn on it. One that cannot be decoded is sent as
/// it is: its label still names it.
pub(super) fn numbered(picture: &str, number: usize) -> String {
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(picture) else {
        return picture.to_string();
    };
    let Ok(image) = image::load_from_memory(&bytes) else {
        return picture.to_string();
    };
    let stamped = DynamicImage::ImageRgb8(with_number(&image, number));
    encode_within(&stamped, u32::MAX).unwrap_or_else(|_| picture.to_string())
}

/// The picture as a base64 JPEG no larger than the model needs.
pub fn encode(image: &DynamicImage) -> Result<String, AiError> {
    encode_within(image, SIDE)
}

pub fn encode_within(image: &DynamicImage, side: u32) -> Result<String, AiError> {
    Ok(base64_of(&jpeg_within(image, side)?))
}

/// The picture as JPEG bytes, its longest side at most `side`.
fn jpeg_within(image: &DynamicImage, side: u32) -> Result<Vec<u8>, AiError> {
    let small = if image.width() > side || image.height() > side {
        image.thumbnail(side, side).to_rgb8()
    } else {
        image.to_rgb8()
    };
    let mut bytes = Cursor::new(Vec::new());
    small
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .map_err(|_| AiError::BadAnswer)?;
    Ok(bytes.into_inner())
}

fn base64_of(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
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
            "DELETE FROM ai_profiles WHERE model <> ?",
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

/// An artwork as sent at this size. Made once from the large copy and kept beside it, so a
/// question does not decode and shrink every design it offers again.
pub(super) async fn artwork_picture(cache: &Path, sha: &str, side: u32) -> Option<String> {
    let sent = sync::sent_artwork_path(cache, sha, side);
    if let Ok(bytes) = tokio::fs::read(&sent).await {
        return Some(base64_of(&bytes));
    }
    let full = sync::full_artwork_path(cache, sha);
    let path = if full.is_file() {
        full
    } else {
        sync::thumb_path(cache, sha)
    };
    let bytes = tokio::fs::read(path).await.ok()?;
    let jpeg = tokio::task::spawn_blocking(move || {
        jpeg_within(&image::load_from_memory(&bytes).ok()?, side).ok()
    })
    .await
    .ok()??;
    // Only made from the large copy: one made from the small thumbnail would stay small.
    if sync::full_artwork_path(cache, sha).is_file() && tokio::fs::write(&sent, &jpeg).await.is_err()
    {
        tracing::warn!("sent artwork not cached");
    }
    Some(base64_of(&jpeg))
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
    ai: &'a Vilao,
    known: HashMap<String, String>,
    /// Sure matches as (artwork, media) saved before this run, whose readings must exist.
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
}

/// The picture of a media file as it is sent: its saved preview, made now if missing. None when
/// it cannot be decoded. One frame stands for a video: it is enough to recognise the product and
/// costs half. The preview is that frame already shrunk, so asking again neither decodes the
/// original nor runs FFmpeg.
pub(super) async fn asked_pictures(
    media_dir: &Path,
    cache: &Path,
    id: &str,
    relative: &str,
    mime: &str,
) -> Vec<String> {
    let Some(preview) = sync::ensure_media_thumb(media_dir, cache, id, relative, mime).await else {
        return Vec::new();
    };
    tokio::fs::read(preview)
        .await
        .map(|bytes| vec![base64_of(&bytes)])
        .unwrap_or_default()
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

pub(super) type Done = HashSet<(String, String)>;

/// The designs a media may belong to, and which of them it was not asked about.
pub(super) fn designs_for<'a>(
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

/// Describes and matches what the active model has not seen yet (see `describe`). Every answer is
/// saved at once, so an interrupted run continues where it stopped.
#[allow(clippy::too_many_arguments)]
pub async fn index(
    db: &SqlitePool,
    cache: &Path,
    media_dir: &Path,
    ai: &Vilao,
    verify_names: bool,
    step: impl Fn(&str),
    progress: impl Fn(u8),
    scan: impl Fn(describe::Scan),
) -> Result<(), IndexError> {
    let model = ai.model.as_str();
    let replaced = super::reset::forget_replaced(db).await?;
    if replaced > 0 {
        tracing::info!(replaced, "answers about replaced artworks dropped");
    }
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
    // Nothing waits to fill a question any more; a wait left by an older version is dropped.
    waiting::clear(db).await?;
    let mut run = Run {
        db,
        ai,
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
        step("AI đọc chữ trên các cặp đã khớp chắc");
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
            let pictures = asked_pictures(media_dir, cache, &item.info.id, relative, mime).await;
            if !pictures.is_empty() {
                unread.push((key, pictures));
            }
        }
        for some in unread.chunks(MAX_READ_PICTURES * PARALLEL) {
            read_artworks(&mut run, some).await?;
        }
    }

    // Artworks first: they do not depend on Telegram, so they are described while media are still
    // downloading. Then each album that is fully downloaded, without waiting for others.
    let mut tally = describe::Tally::default();
    let mut profiles = describe::load(db, model).await?;
    step("AI đọc artwork");
    describe::artworks(db, cache, ai, &references, &mut profiles, &mut tally).await?;
    if tally.unusable() {
        return Err(AiError::BadAnswer.into());
    }
    let (designs, described): (HashMap<_, _>, HashMap<_, _>) = profiles
        .into_iter()
        .partition(|(key, _)| key.starts_with(&art_key("")));
    let albums = describe::albums(db, &media).await?;
    let shared = describe::Shared {
        db,
        cache,
        media_dir,
        ai,
        references: &references,
        done: &done,
        designs: &designs,
        described: &described,
    };
    let settled: HashSet<&str> = albums
        .iter()
        .filter(|files| !describe::asks(&shared, files))
        .flatten()
        .map(|f| f.item.info.id.as_str())
        .collect();
    // Media of albums not fully downloaded yet are not asked now, so they are not settled either.
    scan(describe::Scan::Asking(
        media
            .iter()
            .map(|m| m.info.id.clone())
            .filter(|id| !settled.contains(id.as_str()))
            .collect(),
    ));
    step("AI đọc ảnh/video và so với artwork");
    describe::media(
        &shared,
        &albums,
        &mut tally,
        |files| {
            scan(describe::Scan::Answered(
                files.iter().map(|f| f.item.info.id.clone()).collect(),
            ));
        },
        |p| progress(u8::try_from(p.min(100)).unwrap_or(100)),
    )
    .await?;
    progress(100);
    // A model that never answers usefully (for example one without vision) must be reported.
    if run.answered + tally.answered == 0 && run.failed + tally.failed > 0 {
        return Err(AiError::BadAnswer.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // Eight designs fit in one question; a shared design is counted once.
        let many: Vec<(usize, Vec<&str>)> = vec![
            (1, vec!["a", "b", "c", "d"]),
            (1, vec!["a", "e", "f", "g", "h"]),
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
    fn finds_the_design_a_reason_describes() {
        // The answer that gave a stained-glass sun the number of a clock design.
        let reason = "Khớp hoàn toàn với Design 5 (cùng sản phẩm với Product 3): tâm tròn";
        assert_eq!(named_design(reason), Some(5));
        assert_eq!(named_design("Design 11: mười tia nhọn"), Some(11));
        assert_eq!(named_design("không có thiết kế nào"), None);
        assert_eq!(named_design("Design khác"), None);
    }

    #[test]
    fn prints_the_number_above_the_design() {
        let art = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            600,
            400,
            image::Rgb([128, 128, 128]),
        ));
        let out = with_number(&art, 11);
        let cell = 6;
        assert_eq!((out.width(), out.height()), (600, 400 + 7 * cell));
        // The artwork is moved below the band, not drawn over.
        assert_eq!(out.get_pixel(0, 7 * cell)[0], 128);
        assert_eq!(out.get_pixel(599, 399 + 7 * cell)[0], 128);
        // "1" lights the middle column of its first row; the corner of the band stays black.
        assert_eq!(out.get_pixel(cell + cell, cell)[0], 255);
        assert_eq!(out.get_pixel(0, 0)[0], 0);
        // A second digit is drawn four cells to the right.
        assert_eq!(out.get_pixel(5 * cell + cell, cell)[0], 255);

        let tiny = DynamicImage::ImageRgb8(image::RgbImage::new(10, 10));
        assert!(with_number(&tiny, 16).width() >= 6 * 9);
        let sent = numbered(&encode(&art).unwrap(), 3);
        let back = image::load_from_memory(
            &base64::engine::general_purpose::STANDARD.decode(sent).unwrap(),
        )
        .unwrap();
        assert_eq!(back.height(), 400 + 7 * cell);
        assert_eq!(numbered("not base64!", 3), "not base64!");
    }

    #[test]
    fn both_questions_share_the_comparison_rules() {
        for prompt in [PICK_PROMPT, CONFIRM_PROMPT] {
            assert!(prompt.contains("hanging chains"));
            assert!(prompt.contains("only labels it"));
        }
        assert!(PICK_PROMPT.contains("\"Design N:\""));
        assert!(CONFIRM_PROMPT.contains("\"same\": boolean"));
        let check: Check = json_object(r#"{"same":false,"confidence":80,"reason":"khác"}"#).unwrap();
        assert!(!check.same);
        assert!((unit(check.confidence) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn keeps_lettering_apart_from_subject_keywords() {
        let reading = format!("Mason 2020{SUBJECT_MARK}dinosaur panels");
        assert_eq!(lettering_of(&reading), "Mason 2020");
        assert_eq!(lettering_of("Mason"), "Mason");
    }
}
