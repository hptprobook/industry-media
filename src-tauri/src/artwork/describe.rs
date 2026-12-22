//! Describe first, then match (2026-12-16). Artworks are described ten to a question as soon as
//! they are downloaded, alongside the Telegram downloads. A media album is described in one
//! question once all of its files are downloaded, without waiting for other albums. Each
//! description is JSON in one fixed schema (`Profile`), saved per model in `ai_profiles`, with its
//! lettering copied to `ai_reads` for the name checks of automatic upload.
//!
//! Matching then compares descriptions only (text, no pictures) to name at most `CANDIDATES`
//! designs per file, and a design is taken only once the model, shown that one design beside the
//! file, confirms it. Verdicts go to `ai_pairs` like before, so assignment and upload are unchanged.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use futures_util::future::join_all;
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;
use sqlx::SqlitePool;

use super::ai::{self, AiError, IndexError, Vilao};
use super::store;
use super::sync;
use crate::audit;
use crate::telegram::library;

/// The prompts the saved descriptions were made with. Raise it when a prompt changes, so that
/// everything is described again (and in `reset::STALE`, which drops other versions).
pub const VERSION: i64 = 3;
/// Artworks described in one question.
const ARTWORK_BATCH: usize = 10;
/// Files of one album described in one question; a Telegram album holds at most ten.
const ALBUM_BATCH: usize = 10;
const PARALLEL: usize = 3;
/// Albums asked about at once. Each is its own question, so one slow album holds back no other.
const ALBUMS_AT_ONCE: usize = 5;
/// Design descriptions in one matching question; more are split over several.
const DESIGNS_PER_TEXT: usize = 40;
/// Designs per file that are checked with pictures, best first. Each check is a paid picture
/// question.
const CANDIDATES: usize = 2;
/// Times one picture may be left without a usable answer before it is no longer asked about.
const MAX_TRIES: u8 = 2;
/// Characters of the sha that name a design in the matching question.
const SHORT_ID: usize = 10;

/// Unusable answers per model and picture since the app started. Without a limit the same
/// question is paid for again on every scan.
static TRIES: LazyLock<Mutex<HashMap<(String, String), u8>>> = LazyLock::new(Default::default);

fn left_unanswered(model: &str, key: String) {
    let mut tries = TRIES.lock().unwrap();
    let count = tries.entry((model.to_string(), key)).or_default();
    *count = count.saturating_add(1);
}

fn given_up(model: &str, key: &str) -> bool {
    TRIES
        .lock()
        .unwrap()
        .get(&(model.to_string(), key.to_string()))
        .is_some_and(|count| *count >= MAX_TRIES)
}

/// Asking by hand tries everything again.
pub fn try_again() {
    TRIES.lock().unwrap().clear();
}

/// What a picture shows, in the same words for an artwork sheet and a product.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// One of `CATEGORIES`; for an artwork the SKU of its order wins (see `design_category`).
    #[serde(deserialize_with = "text")]
    pub category: String,
    #[serde(deserialize_with = "text")]
    pub product_type: String,
    #[serde(deserialize_with = "text")]
    pub shape: String,
    #[serde(deserialize_with = "text")]
    pub layout: String,
    #[serde(deserialize_with = "text")]
    pub lettering: String,
    #[serde(deserialize_with = "text")]
    pub counts: String,
    #[serde(deserialize_with = "words")]
    pub motifs: Vec<String>,
    #[serde(deserialize_with = "words")]
    pub colors: Vec<String>,
    #[serde(deserialize_with = "text")]
    pub summary: String,
}

/// Any JSON value as text: models answer a field meant as text with a number, a list or an object.
fn text<'de, D: Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    Ok(match serde_json::Value::deserialize(de)? {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s,
        serde_json::Value::Array(items) => items
            .iter()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    })
}

/// A list of words, given as a list or as one comma-separated text.
fn words<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(de)? {
        serde_json::Value::Array(items) => items
            .iter()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
            .filter(|s| !s.trim().is_empty())
            .collect(),
        serde_json::Value::String(s) => s
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    })
}

/// Product lines, as the order's SKU names them and as the model sorts a picture.
pub const CATEGORIES: [&str; 16] = [
    "CLOCK",
    "COLUMNS",
    "TABLE DECORS",
    "GLASS",
    "FIRE ROASTED",
    "BOOKEND",
    "WIND CHIME",
    "WIND SPINNER",
    "STAKE",
    "TROPHY",
    "EMBLEM",
    "LIGHT SIGN",
    "DISPENSER",
    "SIGN",
    PACKAGING,
    OTHER,
];
const OTHER: &str = "OTHER";
/// A photo of a box, a label or a wrapped product: not a view of the product.
const PACKAGING: &str = "PACKAGING";

/// The product line named by the first words of a SKU, such as `METAL CLOCK / 18 inches / ...`.
/// Fire roasting is a finish, so it is looked for in the whole SKU first. Lines with few orders
/// fall in `OTHER`.
pub fn category_of_sku(sku: &str) -> Option<&'static str> {
    let sku = sku.to_uppercase();
    let line = sku.split('/').next().unwrap_or_default();
    let has = |word: &str| line.contains(word);
    let found = if sku.contains("FIRE ROAST") {
        "FIRE ROASTED"
    } else if has("CLOCK") {
        "CLOCK"
    } else if has("COLUMN") {
        "COLUMNS"
    } else if has("TABLE DECOR") {
        "TABLE DECORS"
    } else if has("BOOKEND") {
        "BOOKEND"
    } else if has("GLASS") {
        "GLASS"
    } else if has("WIND CHIME") {
        "WIND CHIME"
    } else if has("WIND SPINNER") {
        "WIND SPINNER"
    } else if has("STAKE") {
        "STAKE"
    } else if has("TROPHY") || has("AWARD") {
        "TROPHY"
    } else if has("EMBLEM") {
        "EMBLEM"
    } else if has("NEON") || has("CUSTOM LOGO") {
        "LIGHT SIGN"
    } else if has("DISPENSER") {
        "DISPENSER"
    } else if has("SIGN") {
        "SIGN"
    } else if line.trim().is_empty() {
        return None;
    } else {
        OTHER
    };
    Some(found)
}

/// The model's category as one of `CATEGORIES`; anything else is `OTHER`.
fn category(answer: &str) -> &'static str {
    let answer = answer.trim().to_uppercase();
    CATEGORIES
        .iter()
        .find(|c| answer == **c || answer.starts_with(*c))
        .copied()
        .unwrap_or(OTHER)
}

/// What the picture check is told about a product line, on top of the shared rules.
fn hint(category: &str) -> &'static str {
    match category {
        "CLOCK" => "This product is a clock: its hands and movement are added in production; \
compare the face, its numerals, the frame and the figures.",
        "COLUMNS" => "This product is a garden column: four tall side panels and a square top \
piece. The artwork sheet shows them laid flat side by side, with joining tabs and ground stakes. \
The product is usually photographed the same way, flat on the floor with the square piece above \
the panels, and sometimes folded into a square column showing one or two sides; either way the \
figures on the panels must match.",
        "GLASS" => "This product is stained glass: codes and colour names written on the pieces \
of the artwork (GR33, Red 1...) only guide the colours, and the glass colours and textures may \
differ; compare the pieces, their outlines and the layout. Clock hands, chains and stakes are \
hardware.",
        "FIRE ROASTED" => "This metal is torch-coloured (fire roasted): its rainbow colours come \
from heating and never count as a difference; the FIRE-ROASTING text on the sheet is a note.",
        "WIND CHIME" => "This product is a wind chime: the bells, strikers, rings and chains \
hanging from it are hardware added in production; the small charms drawn under the main piece \
hang from it on chains.",
        "WIND SPINNER" => "This product is a wind spinner: rings cut around a central medallion, \
which may be photographed flat or stretched into a spiral; compare the medallion, its figures \
and its lettering; hooks and swivels are hardware.",
        "STAKE" => "This product is a garden stake: its stakes may be drawn on the sheet and be \
missing or apart in the photo.",
        "TABLE DECORS" => "This product is a table decor: its base or stand may be drawn apart on \
the sheet and be attached on the product.",
        "BOOKEND" => "This product is a pair of bookends: the wooden or metal plates at right \
angles are the base, not part of the design.",
        "TROPHY" => "This product is an award: a metal figure on an engraved wooden or acrylic \
base. For awards the engraved lettering decides: when the names, company, award title and year \
read on the product are those of the design, it matches, even if the figure is cut off, seen at \
an angle or only partly visible; a figure of another kind (another object or scene) still rules \
it out. An order of several awards has one sheet showing every copy, each with another name; the \
product matches when it agrees with any one copy, and a photo may show one or several awards.",
        "EMBLEM" => "This product is a polished metal car emblem: reflections and the chrome or \
silver finish are not differences; compare the outline and the lettering.",
        "LIGHT SIGN" => "This product is a lit sign (neon or light box): photos with the light on \
and off show very different colours, so compare only the outline, the lines and the lettering. \
Cables, adapters, the clear backing and mounting screws are hardware.",
        "DISPENSER" => "This product is a drink dispenser: the taps, the wooden stand, the base \
and the coasters are hardware; compare the engraved logo, its lettering and the number of taps.",
        "SIGN" => "A hanging sign may hang from a bracket drawn on the sheet; the bracket, chains \
and clips are hardware.",
        _ => "",
    }
}

/// The fields every description has; one literal, shared by both describing prompts.
macro_rules! profile_fields {
    () => {
        "\"category\": one of CLOCK (has a clock face), COLUMNS (four metal panels joined into a \
square column; on an artwork sheet, four tall panels side by side with a square seen from above), \
TABLE DECORS (stands on a base on a desk or shelf), GLASS (stained glass pieces), FIRE ROASTED \
(metal with rainbow torch colours), BOOKEND (two pieces on wooden bars at right angles), WIND \
CHIME (hanging pieces with bells or chimes), WIND SPINNER (rings cut around a medallion), STAKE \
(sign on stakes for the ground), TROPHY (award on an engraved base), EMBLEM (small polished car \
emblem), LIGHT SIGN (neon or light box), DISPENSER (drink dispenser with taps), SIGN (flat wall or \
hanging sign), OTHER; \"product_type\": one of clock, wall sign, nameplate or door sign, desk plaque or award, \
suncatcher or stained glass, ornament, lamp or night light, garden stake, keychain, mirror, \
board or tray, other; \"shape\": the outline in a few words (round, ten-pointed star, house, \
rectangle, key...); \"layout\": where the main figures and the lettering sit, in one sentence; \
\"lettering\": every word, name, date and number that belongs to the design, copied exactly in \
reading order, letter by letter, empty when there is none; the numerals of a clock face are not \
lettering, count them instead; \"counts\": countable details, such as \
\"10 points, 10 triangles, 12 numerals, 1 person\"; \"motifs\": up to 8 short English keywords for \
the figures; \"colors\": the main colours; \"summary\": at most 30 words in Vietnamese describing \
the design"
    };
}

/// What a description leaves out, on both sides.
macro_rules! ignored {
    () => {
        "Leave out production annotations: dimensions and units (10 in, 9,5 in, cm, mm), \
measurement lines and arrows, processing notes, colour swatches and paint codes (GY24, GR33, \
TDP141, RAL, hex), and colour names written on the pieces of stained glass. Leave out hardware \
added in production: clock hands and movement, wind-chime bells and strikers, stakes, posts, \
hanging chains, rings, ropes, hooks, screws, brackets, LED strips and wiring, the tabs or holes \
they attach to, and bases or stands drawn apart. The black band with a white number at the top of a picture is \
only its label: read the number in it, but do not describe it. "
    };
}

const ARTWORK_PROMPT: &str = concat!(
    "Each picture labelled \"Design N\" is the print design (artwork sheet) of a custom order; N \
is also printed in white in the black band at the top of that picture. Describe every design on \
its own, never mixing details of two pictures. ",
    ignored!(),
    "Answer with only a JSON object {\"items\": [{\"number\": N of the label, \"band\": the number \
you read in the black band of that same picture, ",
    profile_fields!(),
    "}]} with one entry per design."
);

const ALBUM_PROMPT: &str = concat!(
    "Each picture labelled \"File N\" is a photo, or a frame of a video, of a finished custom \
product; the files were sent together, but different files may show different products. N is \
also printed in white in the black band at the top of that picture. Describe the product in \
every file on its own, as its print design would look, never mixing details of two pictures. ",
    ignored!(),
    "Ignore the background, lighting, angle and the colour of the material. Answer with only a JSON \
object {\"items\": [{\"number\": N of the label, \"band\": the number you read in the black band \
of that same picture, ",
    profile_fields!(),
    "}]} with one entry per file. A photo of a shipping box, a shipping label, a packing slip or \
order form, or a product still wrapped or in its box, is not a view of the product: give it \
category PACKAGING and leave the other fields empty. A product shown unwrapped and whole is \
described as usual, even when a box is beside it."
);

const MATCH_PROMPT: &str = "The JSON below describes print designs, each with an \"id\", and \
product files, each with a \"file\" number. For every file, name the designs it may have been made \
from, at most 3, best first. Every description has a product line (\"category\"); a design of \
another line is only a candidate when nothing of the file's own line fits. A design sheet may show \
several copies of one design, each with another name, for an order of several pieces: a file that \
agrees with any one copy fits. Lettering decides first: a missing, added or different name, date or \
phrase rules a design out, except a single letter that the lettering style can explain. Then the \
product type, shape, layout and counts must agree. Colours are not evidence: the colours of a \
design sheet often differ from the material. Keywords may be worded differently for the same \
figure. Give an empty list when no design fits. Copy each id exactly. Answer with only a JSON \
object {\"files\": [{\"file\": number, \"candidates\": [{\"id\": string, \"confidence\": number \
from 0 to 1, \"reason\": text in Vietnamese of at most 30 words}]}]} with one entry per file.";

#[derive(Deserialize)]
struct Described {
    #[serde(default, alias = "designs", alias = "files", alias = "products")]
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(alias = "design", alias = "file")]
    number: usize,
    #[serde(default)]
    band: serde_json::Value,
    #[serde(flatten)]
    profile: Profile,
}

#[derive(Deserialize)]
struct Matches {
    #[serde(default)]
    files: Vec<FileMatch>,
}

#[derive(Deserialize)]
struct FileMatch {
    file: usize,
    #[serde(default)]
    candidates: Vec<Candidate>,
}

#[derive(Deserialize)]
struct Candidate {
    #[serde(deserialize_with = "text")]
    id: String,
    #[serde(default)]
    confidence: f32,
    #[serde(default, deserialize_with = "text")]
    reason: String,
}

/// Answers counted over a run, to stop asking a model that never answers usefully.
#[derive(Debug, Default, Clone, Copy)]
pub struct Tally {
    pub answered: usize,
    pub failed: usize,
}

impl Tally {
    pub fn unusable(&self) -> bool {
        self.answered == 0 && self.failed >= 3
    }

    fn add(&mut self, other: Tally) {
        self.answered += other.answered;
        self.failed += other.failed;
    }
}

fn number_of(value: &serde_json::Value) -> Option<usize> {
    match value {
        serde_json::Value::Number(n) => n.as_u64().and_then(|n| usize::try_from(n).ok()),
        serde_json::Value::String(s) => s
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok(),
        _ => None,
    }
}

/// Descriptions in picture order. One whose number is missing, given twice, or not the number
/// read in its band stays `None`: it may describe another picture, so it is asked about again.
fn in_order(answer: Described, count: usize) -> Vec<Option<Profile>> {
    let mut times = vec![0usize; count];
    let mut out: Vec<Option<Profile>> = (0..count).map(|_| None).collect();
    for item in answer.items {
        let Some(index) = item.number.checked_sub(1).filter(|i| *i < count) else {
            continue;
        };
        times[index] += 1;
        out[index] = (times[index] == 1 && number_of(&item.band) == Some(item.number))
            .then_some(item.profile);
    }
    out
}

/// One question describing the pictures, each labelled and numbered on the picture.
async fn describe(
    ai: &Vilao,
    prompt: &str,
    label: &str,
    pictures: &[String],
) -> Result<Vec<Option<Profile>>, AiError> {
    let parts: Vec<ai::Part> = pictures
        .iter()
        .enumerate()
        .map(|(i, picture)| (format!("{label} {}", i + 1), ai::numbered(picture, i + 1)))
        .collect();
    let answer: Described = ai.chat(prompt, &parts).await?;
    let profiles = in_order(answer, pictures.len());
    if profiles.iter().all(Option::is_none) {
        return Err(AiError::BadAnswer);
    }
    Ok(profiles)
}

/// The descriptions of the active model at the current version, by key (`art:` or `media:`).
pub async fn load(db: &SqlitePool, model: &str) -> Result<HashMap<String, Profile>, IndexError> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT key, profile FROM ai_profiles WHERE model = ? AND version = ?")
            .bind(model)
            .bind(VERSION)
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(key, json)| Some((key, serde_json::from_str(&json).ok()?)))
        .collect())
}

async fn save(db: &SqlitePool, key: &str, model: &str, profile: &Profile) -> Result<(), IndexError> {
    let json = serde_json::to_string(profile).map_err(|_| AiError::BadAnswer)?;
    sqlx::query(
        "INSERT OR REPLACE INTO ai_profiles(key, model, version, profile) VALUES (?, ?, ?, ?)",
    )
    .bind(key)
    .bind(model)
    .bind(VERSION)
    .bind(json)
    .execute(db)
    .await?;
    ai::save_read(
        db,
        key,
        model,
        &ai::reading(&profile.lettering, &profile.motifs.join(", ")),
    )
    .await?;
    Ok(())
}

/// Saves what was described and counts the rest; an error other than a bad answer is returned.
async fn keep(
    db: &SqlitePool,
    model: &str,
    keys: &[String],
    answer: Result<Vec<Option<Profile>>, AiError>,
    known: &mut HashMap<String, Profile>,
    tally: &mut Tally,
) -> Result<(), IndexError> {
    match answer {
        Ok(profiles) => {
            for (key, profile) in keys.iter().zip(profiles) {
                let Some(profile) = profile else {
                    left_unanswered(model, key.clone());
                    tally.failed += 1;
                    continue;
                };
                save(db, key, model, &profile).await?;
                known.insert(key.clone(), profile);
                tally.answered += 1;
            }
            Ok(())
        }
        Err(AiError::BadAnswer) => {
            keys.iter()
                .for_each(|key| left_unanswered(model, key.clone()));
            tally.failed += 1;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

/// Describes every artwork that has no description yet, ten to a question.
pub async fn artworks(
    db: &SqlitePool,
    cache: &Path,
    ai: &Vilao,
    references: &[store::Reference],
    known: &mut HashMap<String, Profile>,
    tally: &mut Tally,
) -> Result<(), IndexError> {
    let model = ai.model.as_str();
    let lines: HashMap<String, &str> = references
        .iter()
        .filter_map(|r| {
            let line = r.orders.iter().find_map(|o| o.sku.as_deref().and_then(category_of_sku))?;
            Some((ai::art_key(&r.sha256), line))
        })
        .collect();
    let mut todo: Vec<(String, String)> = Vec::new();
    for reference in references {
        let key = ai::art_key(&reference.sha256);
        if known.contains_key(&key) || given_up(model, &key) || todo.iter().any(|(k, _)| *k == key) {
            continue;
        }
        if let Some(picture) = ai::artwork_picture(cache, &reference.sha256, ai::SIDE).await {
            todo.push((key, picture));
        }
    }
    let batches: Vec<&[(String, String)]> = todo.chunks(ARTWORK_BATCH).collect();
    for group in batches.chunks(PARALLEL) {
        if tally.unusable() {
            break;
        }
        let answers = join_all(group.iter().map(|batch| async move {
            let pictures: Vec<String> = batch.iter().map(|(_, p)| p.clone()).collect();
            describe(ai, ARTWORK_PROMPT, "Design", &pictures).await
        }))
        .await;
        // Everything paid for is saved before an error ends the run.
        let mut fatal = None;
        for (batch, answer) in group.iter().zip(answers) {
            let keys: Vec<String> = batch.iter().map(|(k, _)| k.clone()).collect();
            // The order's SKU names the product line better than a look at the sheet.
            let answer = answer.map(|profiles| {
                profiles
                    .into_iter()
                    .zip(&keys)
                    .map(|(profile, key)| {
                        profile.map(|mut profile| {
                            if let Some(line) = lines.get(key) {
                                profile.category = (*line).to_string();
                            }
                            profile
                        })
                    })
                    .collect()
            });
            if let Err(error) = keep(db, model, &keys, answer, known, tally).await {
                fatal = Some(error);
            }
        }
        if let Some(error) = fatal {
            return Err(error);
        }
    }
    Ok(())
}

/// A downloaded file waiting for an order, as the matching needs it.
pub struct File<'a> {
    pub item: &'a store::MediaItem,
    pub relative: String,
    pub mime: String,
}

/// Albums whose every file is downloaded, in the order they were sent. A message outside any
/// album is an album of one.
/// id, file, MIME type, account, chat, album, message, whether the album is still downloading.
type MediaRow = (String, String, String, String, i64, Option<i64>, i64, bool);

pub async fn albums<'a>(
    db: &SqlitePool,
    media: &'a [store::MediaItem],
) -> Result<Vec<Vec<File<'a>>>, IndexError> {
    let rows: Vec<MediaRow> = sqlx::query_as(
        "SELECT m.id, m.local_file_path, m.mime_type, CAST(m.account_id AS TEXT), m.chat_id,
                m.grouped_id, m.message_id,
                m.grouped_id IS NOT NULL AND EXISTS(
                    SELECT 1 FROM telegram_media o
                    WHERE o.account_id = m.account_id AND o.chat_id = m.chat_id
                      AND o.grouped_id = m.grouped_id
                      AND o.download_status IN ('pending', 'downloading'))
         FROM telegram_media m
         WHERE m.download_status = 'completed' AND m.local_file_path IS NOT NULL
         ORDER BY m.chat_id, m.message_id",
    )
    .fetch_all(db)
    .await?;
    let items: HashMap<&str, &store::MediaItem> =
        media.iter().map(|m| (m.info.id.as_str(), m)).collect();
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<File<'a>>> = HashMap::new();
    let mut unfinished: HashSet<String> = HashSet::new();
    for (id, relative, mime, account, chat, grouped, message, incomplete) in rows {
        let Some(item) = items.get(id.as_str()) else {
            continue;
        };
        let album = match grouped {
            Some(group) => format!("{account}:{chat}:g{group}"),
            None => format!("{account}:{chat}:m{message}"),
        };
        if incomplete {
            unfinished.insert(album.clone());
        }
        let files = groups.entry(album.clone()).or_insert_with(|| {
            order.push(album);
            Vec::new()
        });
        files.push(File {
            item,
            relative,
            mime,
        });
    }
    Ok(order
        .into_iter()
        .filter(|album| !unfinished.contains(album))
        .filter_map(|album| groups.remove(&album))
        .collect())
}

/// What one album needs that is shared by every album of the run.
pub struct Shared<'a> {
    pub db: &'a SqlitePool,
    pub cache: &'a Path,
    pub media_dir: &'a Path,
    pub ai: &'a Vilao,
    pub references: &'a [store::Reference],
    pub done: &'a HashSet<(String, String)>,
    /// Artwork descriptions, read only while albums are asked about.
    pub designs: &'a HashMap<String, Profile>,
    /// Media descriptions saved before this run.
    pub described: &'a HashMap<String, Profile>,
}

/// What the media part of a scan has settled, so automatic upload can start before it ends.
pub enum Scan {
    /// The media still to be asked about in this run.
    Asking(Vec<String>),
    /// An album whose files have all been answered.
    Answered(Vec<String>),
}

/// Whether some file of the album has a design it was not asked about yet.
pub fn asks(shared: &Shared<'_>, files: &[File<'_>]) -> bool {
    files.iter().any(|f| {
        if given_up(&shared.ai.model, &ai::media_key(&f.item.info.id)) {
            return false;
        }
        !ai::designs_for(shared.references, f.item, shared.done)
            .1
            .is_empty()
    })
}

/// Describes, then matches, every album that has a file with a design not answered yet,
/// `ALBUMS_AT_ONCE` at a time; the next album starts as soon as any one is done.
pub async fn media(
    shared: &Shared<'_>,
    albums: &[Vec<File<'_>>],
    tally: &mut Tally,
    answered: impl Fn(&[File<'_>]),
    progress: impl Fn(usize),
) -> Result<(), IndexError> {
    let waiting: Vec<&Vec<File>> = albums.iter().filter(|files| asks(shared, files)).collect();
    let mut queue = waiting.iter().copied();
    let mut asked = FuturesUnordered::new();
    asked.extend(
        queue
            .by_ref()
            .take(ALBUMS_AT_ONCE)
            .map(|files| asked_album(shared, files)),
    );
    let mut finished = 0;
    while let Some((answer, files)) = asked.next().await {
        asked.extend(queue.next().map(|files| asked_album(shared, files)));
        // Answers are saved as they come, so the albums still asking are simply asked again later.
        tally.add(answer?);
        answered(files);
        finished += 1;
        progress(finished * 100 / waiting.len().max(1));
        if tally.unusable() {
            break;
        }
    }
    Ok(())
}

async fn asked_album<'s, 'f>(
    shared: &Shared<'_>,
    files: &'s [File<'f>],
) -> (Result<Tally, IndexError>, &'s [File<'f>]) {
    (album(shared, files).await, files)
}

/// One album: describes the files that need it, compares the descriptions with every design still
/// open for them, then checks the candidates with pictures.
async fn album(shared: &Shared<'_>, files: &[File<'_>]) -> Result<Tally, IndexError> {
    let ai = shared.ai;
    let model = ai.model.as_str();
    let mut tally = Tally::default();
    let mut pictures: Vec<Vec<String>> = Vec::with_capacity(files.len());
    for file in files {
        pictures.push(
            ai::asked_pictures(
                shared.media_dir,
                shared.cache,
                &file.item.info.id,
                &file.relative,
                &file.mime,
            )
            .await,
        );
    }

    // Descriptions, one question for the files of the album that have none.
    let mut known: HashMap<String, Profile> = HashMap::new();
    let mut todo: Vec<(String, String)> = Vec::new();
    for (file, pictures) in files.iter().zip(&pictures) {
        let key = ai::media_key(&file.item.info.id);
        if let Some(profile) = shared.described.get(&key) {
            known.insert(key, profile.clone());
        } else if let Some(picture) = pictures.first().filter(|_| !given_up(model, &key)) {
            todo.push((key, picture.clone()));
        }
    }
    for batch in todo.chunks(ALBUM_BATCH) {
        let shown: Vec<String> = batch.iter().map(|(_, p)| p.clone()).collect();
        let keys: Vec<String> = batch.iter().map(|(k, _)| k.clone()).collect();
        let answer = describe(ai, ALBUM_PROMPT, "File", &shown).await;
        keep(shared.db, model, &keys, answer, &mut known, &mut tally).await?;
    }

    // Photos of boxes and labels say nothing about the design: removed from the app.
    let packaging: Vec<String> = files
        .iter()
        .filter(|f| f.mime.starts_with("image/"))
        .filter(|f| {
            known
                .get(&ai::media_key(&f.item.info.id))
                .is_some_and(|p| category(&p.category) == PACKAGING)
        })
        .map(|f| f.item.info.id.clone())
        .collect();
    if !packaging.is_empty() {
        let thumbnail = |id: &str| sync::media_thumb_path(shared.cache, id);
        let dirs = library::Dirs {
            media: shared.media_dir,
            thumbnail: &thumbnail,
        };
        let removed = library::delete_packaging(shared.db, &dirs, &packaging).await?;
        audit::record(
            shared.db,
            audit::Actor::System,
            "media.deleted",
            None,
            Some(&json!({
                "reason": "packaging photo",
                "deleted": removed.deleted,
                "failed": removed.failed,
                "mediaIds": packaging,
            })),
        )
        .await?;
    }

    // The files to match, each with its open designs that are described.
    let mut open: Vec<Open> = Vec::new();
    for (file, pictures) in files.iter().zip(&pictures) {
        let Some(profile) = known.get(&ai::media_key(&file.item.info.id)) else {
            continue;
        };
        if category(&profile.category) == PACKAGING {
            continue;
        }
        if given_up(model, &ai::media_key(&file.item.info.id)) {
            continue;
        }
        let (wanted, unanswered) = ai::designs_for(shared.references, file.item, shared.done);
        let designs: Vec<&str> = wanted
            .iter()
            .map(|r| r.sha256.as_str())
            .filter(|sha| unanswered.contains(sha))
            .filter(|sha| shared.designs.contains_key(&ai::art_key(sha)))
            .collect();
        if !designs.is_empty() && !pictures.is_empty() {
            open.push(Open {
                id: &file.item.info.id,
                category: category(&profile.category),
                profile: profile.clone(),
                pictures: pictures.as_slice(),
                designs,
            });
        }
    }
    if open.is_empty() {
        return Ok(tally);
    }
    let design_category = |sha: &str| design_category(shared, sha);

    // Only designs of the file's own product line are read and checked. Every other order used to
    // be compared too whenever a file had no match, which paid again for each leftover on every
    // new order. A file of no known line is still compared with everything, and the review button
    // still looks at all designs.
    let lines: HashSet<&str> = shared
        .references
        .iter()
        .map(|r| design_category(&r.sha256))
        .collect();
    let first: Vec<Vec<&str>> = open
        .iter()
        .map(|o| {
            if o.category == OTHER || !lines.contains(o.category) {
                return o.designs.clone();
            }
            o.designs
                .iter()
                .copied()
                .filter(|sha| design_category(sha) == o.category)
                .collect()
        })
        .collect();
    let mut state: Vec<Outcome> = (0..open.len()).map(|_| Outcome::default()).collect();
    // Designs confirmed for a file of this album, tried first for its other files.
    let mut hits: Vec<&str> = Vec::new();
    for pass in 0..2 {
        // The second pass compares nothing new: it tries the designs confirmed for other files of
        // the album, such as the photo matched after its video was looked at.
        let ranked = if pass == 0 && !first.iter().all(Vec::is_empty) {
            rank(shared, &open, &first, &mut tally).await?
        } else {
            vec![(HashSet::new(), Vec::new()); open.len()]
        };
        for (i, (compared, named)) in ranked.into_iter().enumerate() {
            let o = &open[i];
            let s = &mut state[i];
            s.compared.extend(compared);
            if !s.pending() {
                continue;
            }
            let mut candidates: Vec<(&str, String)> = Vec::new();
            // Awards are told apart by their engraving: a design whose lettering holds the
            // file's goes first.
            let by_text = text_match(shared, o);
            if let Some(sha) = by_text {
                candidates.push((sha, "Chữ khắc trùng khớp artwork (nhóm TROPHY ưu tiên chữ)".into()));
            }
            for hit in &hits {
                if o.designs.contains(hit) {
                    candidates.push((*hit, "Cùng album với file đã xác nhận khớp".to_string()));
                }
            }
            candidates.extend(named.into_iter().map(|(sha, _, reason)| (sha, reason)));
            let mut seen = HashSet::new();
            candidates.retain(|(sha, _)| !s.tried.contains(sha) && seen.insert(*sha));
            candidates.truncate(CANDIDATES + hits.len());
            for (sha, reason) in candidates {
                let Some(design) = ai::artwork_picture(shared.cache, sha, ai::SIDE).await else {
                    continue;
                };
                let check = match ai
                    .confirm(&ai::numbered(&design, 1), o.pictures, hint(design_category(sha)))
                    .await
                {
                    Ok(check) => check,
                    Err(AiError::BadAnswer) => {
                        tally.failed += 1;
                        s.unsettled = true;
                        break;
                    }
                    Err(error) => return Err(error.into()),
                };
                tally.answered += 1;
                s.tried.insert(sha);
                if check.same {
                    s.verdicts.push((
                        sha,
                        true,
                        // The pictures decide; the text comparison only chose what to show.
                        ai::unit(check.confidence),
                        format!("{reason} — Xác nhận hình: {}", check.reason),
                    ));
                    s.found = true;
                    if !hits.contains(&sha) {
                        hits.push(sha);
                    }
                    break;
                }
                s.verdicts.push((
                    sha,
                    false,
                    0.0,
                    format!(
                        "Mô tả gần giống ({reason}) nhưng xác nhận hình không khớp: {}",
                        check.reason
                    ),
                ));
            }
        }
    }

    // An award whose engraving matches one design alone is proposed even when the picture check
    // refused it, below the automatic upload threshold.
    for (i, o) in open.iter().enumerate() {
        if !state[i].pending() {
            continue;
        }
        if let Some(sha) = text_match(shared, o) {
            let s = &mut state[i];
            let seen = s
                .verdicts
                .iter()
                .find(|v| v.0 == sha)
                .map(|v| format!(" Hình: {}", v.3))
                .unwrap_or_default();
            s.verdicts.retain(|v| v.0 != sha);
            s.verdicts.push((
                sha,
                true,
                0.85,
                format!("Chữ khắc trùng khớp đúng một artwork (nhóm TROPHY ưu tiên chữ).{seen}"),
            ));
            s.found = true;
        }
    }

    // A file of the album with exactly the same lettering as a confirmed one shows the same
    // product, often a close-up the picture check could not place.
    let confirmed: Vec<(usize, &str, f32)> = state
        .iter()
        .enumerate()
        .filter_map(|(j, s)| s.verdicts.iter().find(|v| v.1).map(|v| (j, v.0, v.2)))
        .collect();
    for (i, o) in open.iter().enumerate() {
        let mine = letters(&o.profile.lettering);
        if !state[i].pending() || mine.chars().count() < 4 {
            continue;
        }
        let sibling = confirmed.iter().find(|(j, sha, _)| {
            o.designs.contains(sha) && letters(&open[*j].profile.lettering) == mine
        });
        if let Some(&(_, sha, confidence)) = sibling {
            let s = &mut state[i];
            let seen = s
                .verdicts
                .iter()
                .find(|v| v.0 == sha)
                .map(|v| format!(" Ảnh này: {}", v.3))
                .unwrap_or_default();
            s.verdicts.retain(|v| v.0 != sha);
            s.verdicts.push((
                sha,
                true,
                // Below the automatic upload threshold: the pictures did not confirm this file.
                confidence.min(0.85),
                format!("Cùng album và chữ giống hệt file đã xác nhận khớp.{seen}"),
            ));
            s.found = true;
        }
    }

    for ((o, s), own) in open.iter().zip(&state).zip(&first) {
        // A check without a usable answer leaves the file to be asked about again.
        if s.unsettled {
            left_unanswered(model, ai::media_key(o.id));
            continue;
        }
        let given: HashSet<&str> = s.verdicts.iter().map(|v| v.0).collect();
        let mut tx = shared.db.begin().await?;
        for (sha, matched, confidence, reason) in &s.verdicts {
            save_pair(&mut tx, sha, o.id, model, *matched, *confidence, reason).await?;
        }
        let mut missing = false;
        for sha in o.designs.iter().filter(|sha| !given.contains(*sha)) {
            let reason = if s.compared.contains(sha) {
                "Mô tả (JSON) không giống, chưa so bằng hình."
            } else if s.found {
                "Không so: file đã được xác nhận khớp artwork khác."
            } else if !own.contains(sha) {
                "Không so: khác dòng sản phẩm."
            } else {
                // Its text question had no usable answer: asked again next time.
                missing = true;
                continue;
            };
            save_pair(&mut tx, sha, o.id, model, false, 0.0, reason).await?;
        }
        tx.commit().await?;
        if missing {
            left_unanswered(model, ai::media_key(o.id));
        }
    }
    Ok(tally)
}

/// Letters and digits only, in capitals: lettering compared whatever its spacing and punctuation.
fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_uppercase)
        .collect()
}

/// For an award, the one open TROPHY design whose lettering contains the file's whole lettering.
/// None when the file is not an award, reads too little, or several designs hold the same text.
fn text_match<'f>(shared: &Shared<'_>, o: &Open<'f>) -> Option<&'f str> {
    const MIN_LETTERS: usize = 8;
    let mine = letters(&o.profile.lettering);
    if mine.chars().count() < MIN_LETTERS {
        return None;
    }
    let mut found = o.designs.iter().copied().filter(|sha| {
        design_category(shared, sha) == "TROPHY"
            && (o.category == "TROPHY" || o.category == OTHER)
            && shared
                .designs
                .get(&ai::art_key(sha))
                .is_some_and(|p| letters(&p.lettering).contains(&mine))
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// A file of an album being matched.
struct Open<'f> {
    id: &'f str,
    category: &'static str,
    profile: Profile,
    pictures: &'f [String],
    designs: Vec<&'f str>,
}

/// What happened to one file over the passes.
#[derive(Default)]
struct Outcome<'f> {
    /// Designs whose descriptions were compared with the file's.
    compared: HashSet<&'f str>,
    /// Designs checked with pictures.
    tried: HashSet<&'f str>,
    verdicts: Vec<(&'f str, bool, f32, String)>,
    found: bool,
    unsettled: bool,
}

impl Outcome<'_> {
    fn pending(&self) -> bool {
        !self.found && !self.unsettled
    }
}

/// The product line of a design: from the SKU of its orders, else as the model saw it.
fn design_category(shared: &Shared<'_>, sha: &str) -> &'static str {
    let from_sku = shared
        .references
        .iter()
        .find(|r| r.sha256 == sha)
        .and_then(|r| r.orders.iter().find_map(|o| o.sku.as_deref().and_then(category_of_sku)));
    from_sku.unwrap_or_else(|| {
        shared
            .designs
            .get(&ai::art_key(sha))
            .map_or(OTHER, |p| category(&p.category))
    })
}

/// For one file: the designs compared, and the candidates named as (sha, confidence, reason).
type Ranked<'f> = (HashSet<&'f str>, Vec<(&'f str, f32, String)>);

/// Text questions comparing each file's description with the designs wanted for it, at most
/// `DESIGNS_PER_TEXT` designs a question. Per file: the designs compared, and the candidates named,
/// best first, as (sha, confidence, reason).
async fn rank<'f>(
    shared: &Shared<'_>,
    open: &[Open<'f>],
    wanted: &[Vec<&'f str>],
    tally: &mut Tally,
) -> Result<Vec<Ranked<'f>>, IndexError> {
    let ai = shared.ai;
    let mut all: Vec<&str> = Vec::new();
    for designs in wanted {
        for sha in designs {
            if !all.contains(sha) {
                all.push(sha);
            }
        }
    }
    let mut out: Vec<Ranked> = vec![(HashSet::new(), Vec::new()); open.len()];
    for chunk in all.chunks(DESIGNS_PER_TEXT) {
        let asked: Vec<usize> = (0..open.len())
            .filter(|i| wanted[*i].iter().any(|sha| chunk.contains(sha)))
            .collect();
        let designs: Vec<serde_json::Value> = chunk
            .iter()
            .map(|sha| {
                let mut profile = shared.designs[&ai::art_key(sha)].clone();
                profile.category = design_category(shared, sha).to_string();
                json!({ "id": &sha[..SHORT_ID.min(sha.len())], "design": profile })
            })
            .collect();
        let products: Vec<serde_json::Value> = asked
            .iter()
            .enumerate()
            .map(|(n, i)| json!({ "file": n + 1, "product": open[*i].profile }))
            .collect();
        let data = json!({ "designs": designs, "files": products });
        let prompt = format!("{MATCH_PROMPT}\n\n{data}");
        let answer: Matches = match ai.chat(&prompt, &[]).await {
            Ok(answer) => answer,
            Err(AiError::BadAnswer) => {
                tally.failed += 1;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        tally.answered += 1;
        let mut seen = HashSet::new();
        for entry in answer.files {
            let Some(&i) = entry.file.checked_sub(1).and_then(|n| asked.get(n)) else {
                continue;
            };
            if !seen.insert(i) {
                continue;
            }
            let mine: Vec<&str> = wanted[i]
                .iter()
                .copied()
                .filter(|sha| chunk.contains(sha))
                .collect();
            out[i].0.extend(mine.iter().copied());
            for candidate in entry.candidates {
                let id = candidate.id.trim().to_ascii_lowercase();
                if id.is_empty() {
                    continue;
                }
                if let Some(sha) = mine.iter().find(|sha| sha.starts_with(&id)) {
                    out[i]
                        .1
                        .push((sha, ai::unit(candidate.confidence), candidate.reason));
                }
            }
        }
    }
    for (_, named) in &mut out {
        named.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut seen = HashSet::new();
        named.retain(|(sha, ..)| seen.insert(*sha));
        named.truncate(CANDIDATES);
    }
    Ok(out)
}

async fn save_pair(
    tx: &mut sqlx::SqliteConnection,
    sha: &str,
    media_id: &str,
    model: &str,
    matched: bool,
    confidence: f32,
    reason: &str,
) -> Result<(), IndexError> {
    sqlx::query(
        "INSERT OR REPLACE INTO ai_pairs
           (sha256, media_id, model, matched, confidence, reason, elapsed_ms)
         VALUES (?, ?, ?, ?, ?, ?, 0)",
    )
    .bind(sha)
    .bind(media_id)
    .bind(model)
    .bind(matched)
    .bind(confidence)
    .bind(reason)
    .execute(tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(json: &str) -> Described {
        ai::json_object(json).unwrap()
    }

    #[test]
    fn keeps_only_descriptions_under_their_own_number() {
        let profiles = in_order(
            answer(
                r#"{"items":[
                    {"number":1,"band":1,"shape":"round","lettering":"JOHN"},
                    {"number":2,"band":"5","shape":"star"},
                    {"number":3,"band":3,"shape":"house"},
                    {"number":3,"band":3,"shape":"key"},
                    {"number":9,"band":9}
                ]}"#,
            ),
            4,
        );
        let shapes: Vec<_> = profiles
            .iter()
            .map(|p| p.as_ref().map(|p| p.shape.as_str()))
            .collect();
        // 2 read another band, 3 was answered twice, 4 not at all.
        assert_eq!(shapes, [Some("round"), None, None, None]);
        assert_eq!(profiles[0].as_ref().unwrap().lettering, "JOHN");
    }

    #[test]
    fn reads_fields_in_whatever_form_they_come() {
        let profile: Profile = serde_json::from_str(
            r#"{"counts":{"points":10},"motifs":"sun, rays ,","colors":["red",1],
                "lettering":["MAX","2026"],"summary":null}"#,
        )
        .unwrap();
        assert_eq!(profile.counts, r#"{"points":10}"#);
        assert_eq!(profile.motifs, ["sun", "rays"]);
        assert_eq!(profile.colors, ["red", "1"]);
        assert_eq!(profile.lettering, "MAX, 2026");
        assert_eq!(profile.summary, "");
    }

    #[test]
    fn names_the_product_line_from_the_sku() {
        let line = |sku| category_of_sku(sku);
        assert_eq!(line("METAL CLOCK / 18 inches / Black / Wall"), Some("CLOCK"));
        assert_eq!(line("GARDEN COLUMNS / 18 inches / Natural Rust / Metal"), Some("COLUMNS"));
        assert_eq!(line("TABLE DECORS / 8 inches / BLACK 2 sides / ĐẾ GỖ CAO"), Some("TABLE DECORS"));
        assert_eq!(line("STAINED GLASS ART / 8 inches / Multicoloured / Glasses"), Some("GLASS"));
        assert_eq!(line("WIND CHIME / 14 inches / UV Printed / Bell"), Some("WIND CHIME"));
        assert_eq!(line("METAL STAKE / 14 inches / RUSTY / TWO STAKES"), Some("STAKE"));
        assert_eq!(line("METAL SIGN WALL ART / 8 inches / BLACK 1 side / WITHOUT LIGHT"), Some("SIGN"));
        assert_eq!(line("METAL SIGN / 18 inches / Fire Roasted / Wall"), Some("FIRE ROASTED"));
        assert_eq!(line("TROPHY AWARDS / 10 inches / BLACK 2 sides / Metal"), Some("TROPHY"));
        assert_eq!(line("3D CAR EMBLEMS / 4 inches / Silver / Inox"), Some("EMBLEM"));
        assert_eq!(line("NEON SIGN / 20 inches / White / Mica"), Some("LIGHT SIGN"));
        assert_eq!(line("CUSTOM LOGO / 20 inches / Gold Mirror ACP / LIGHT BOX"), Some("LIGHT SIGN"));
        assert_eq!(line("WHISKEY DISPENSER / 10 inches / Natural Wood Color / Wooden"), Some("DISPENSER"));
        assert_eq!(line("WIND SPINNER / 8 inches / Black / Metal"), Some("WIND SPINNER"));
        assert_eq!(line("HANGING SIGN / 12 inches / Black / Metal"), Some("SIGN"));
        assert_eq!(line("HOUSE NUMBERS / 12 inches / Black / Metal"), Some("OTHER"));
        assert_eq!(line(""), None);
        assert_eq!(category("columns"), "COLUMNS");
        assert_eq!(category("Wind chime"), "WIND CHIME");
        assert_eq!(category("lamp"), "OTHER");
        assert!(hint("COLUMNS").contains("laid flat"));
        assert_eq!(category("packaging"), "PACKAGING");
        assert_eq!(hint("OTHER"), "");
    }

    #[test]
    fn stops_asking_after_repeated_unusable_answers() {
        left_unanswered("limit-test", "media:x".into());
        assert!(!given_up("limit-test", "media:x"));
        left_unanswered("limit-test", "media:x".into());
        assert!(given_up("limit-test", "media:x"));
        assert!(!given_up("another-model", "media:x"));
    }

    #[test]
    fn prompts_ask_for_the_band_number_and_the_same_fields() {
        for prompt in [ARTWORK_PROMPT, ALBUM_PROMPT] {
            assert!(prompt.contains("\"band\""));
            assert!(prompt.contains("\"lettering\""));
            assert!(prompt.contains("hanging chains"));
            assert!(prompt.contains("wind-chime bells"));
            assert!(prompt.contains("\"category\""));
        }
        assert!(MATCH_PROMPT.contains("Colours are not evidence"));
    }
}
