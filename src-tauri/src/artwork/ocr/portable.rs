//! Offline PP-OCRv6 medium on all platforms, using models installed with the app.
use std::path::PathBuf;
use std::sync::OnceLock;

use image::{DynamicImage, RgbImage};

use super::paddle::Engine;
use super::{OcrError, TextBlock};
use crate::artwork::cutout::on_white;
use crate::artwork::text_match::CURVED;

const MAX_SIDE: u32 = 2048;
/// A line read with less certainty is looked at again.
const SURE: f32 = 0.9;
/// In pixels: only lettering this wide is worth the time of a second look.
const LARGE_LINE: f32 = 200.0;
const SECOND_LOOKS: usize = 3;
static MODEL_DIR: OnceLock<PathBuf> = OnceLock::new();
static ENGINE: OnceLock<Result<Engine, OcrError>> = OnceLock::new();
// Wait asynchronously before entering the blocking pool, even if several callers request OCR.
static READER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) fn set_model_dir(dir: PathBuf) {
    let _ = MODEL_DIR.set(dir);
}

fn model_dir() -> PathBuf {
    let source = || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/ppocr");
    match MODEL_DIR.get() {
        // `tauri dev` and tests run without installed resources.
        Some(dir) if !cfg!(debug_assertions) || dir.join("rec.onnx").is_file() => dir.clone(),
        _ => source(),
    }
}

fn engine() -> Result<&'static Engine, OcrError> {
    ENGINE
        .get_or_init(|| {
            Engine::load(&model_dir()).map_err(|error| {
                tracing::warn!(%error, "portable OCR model initialization failed");
                OcrError::Failed
            })
        })
        .as_ref()
        .map_err(|error| *error)
}

fn failed(error: String) -> OcrError {
    tracing::warn!(%error, "portable OCR failed");
    OcrError::Failed
}

fn prepared(image: DynamicImage) -> Result<RgbImage, OcrError> {
    if image.width() == 0 || image.height() == 0 {
        return Err(OcrError::Failed);
    }
    let image = if image.width().max(image.height()) > MAX_SIDE {
        image.thumbnail(MAX_SIDE, MAX_SIDE)
    } else {
        image
    };
    Ok(on_white(&image))
}

/// The lines of one picture for matching: straight ones, those bent along an arc, and with
/// `second_look` another reading of large lettering that came out doubtful (unlit neon).
fn all_lines(engine: &Engine, image: &RgbImage, second_look: bool) -> Result<Vec<String>, String> {
    let (blocks, curved) = engine.read_with_curves(image)?;
    let mut doubtful: Vec<&TextBlock> = blocks
        .iter()
        .filter(|b| {
            second_look
                && b.confidence.is_some_and(|c| c < SURE)
                && b.width * image.width() as f32 >= LARGE_LINE
        })
        .collect();
    doubtful.sort_by(|a, b| (b.width * b.height).total_cmp(&(a.width * a.height)));
    let mut texts: Vec<String> = blocks.iter().map(|b| b.text.clone()).collect();
    for block in doubtful.into_iter().take(SECOND_LOOKS) {
        let (width, height) = (image.width() as f32, image.height() as f32);
        let margin = block.height * height * 0.1;
        let x = (block.x * width - margin).max(0.0);
        let y = (block.y * height - margin).max(0.0);
        let crop = image::imageops::crop_imm(
            image,
            x as u32,
            y as u32,
            (block.width * width + 2.0 * margin).min(width - x) as u32,
            (block.height * height + 2.0 * margin).min(height - y) as u32,
        )
        .to_image();
        for again in engine.read(&crop)? {
            if !texts.contains(&again.text) {
                texts.push(again.text);
            }
        }
    }
    texts.extend(curved.into_iter().map(|line| format!("{CURVED}{line}")));
    Ok(texts)
}

pub(super) async fn read(images: Vec<DynamicImage>, second_look: bool) -> Result<String, OcrError> {
    if images.is_empty() {
        return Ok(String::new());
    }
    let _one = READER.lock().await;
    tokio::task::spawn_blocking(move || {
        let engine = engine()?;
        let mut texts = Vec::new();
        for image in images {
            let image = prepared(image)?;
            texts.extend(all_lines(engine, &image, second_look).map_err(failed)?);
        }
        Ok(texts.join("\n"))
    })
    .await
    .map_err(|_| OcrError::Failed)?
}

/// Line boxes let OrderID extraction distinguish a row value from unrelated barcodes.
pub(super) async fn blocks(image: DynamicImage) -> Result<Vec<TextBlock>, OcrError> {
    let _one = READER.lock().await;
    tokio::task::spawn_blocking(move || engine()?.read(&prepared(image)?).map_err(failed))
        .await
        .map_err(|_| OcrError::Failed)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artwork::ocr::TextReader;

    #[tokio::test]
    async fn bundled_models_read_english_and_an_order_code_offline() {
        let image =
            image::load_from_memory(include_bytes!("../../../tests/fixtures/ocr-english.png"))
                .unwrap();
        let text = read(vec![image], true).await.unwrap().to_uppercase();
        assert!(text.contains("INDUSTRY MEDIA"), "{text}");
        assert!(text.contains("LYN502518"), "{text}");
        let words = crate::artwork::text_match::words("Industry Media");
        let haystack = crate::artwork::text_match::Haystack::new(&text);
        assert!(haystack.find(&words).is_some());
        assert!(haystack
            .find(&crate::artwork::text_match::words("Different Artwork"))
            .is_none());
    }

    #[tokio::test]
    async fn line_boxes_keep_text_and_normalized_geometry() {
        let image =
            image::load_from_memory(include_bytes!("../../../tests/fixtures/ocr-english.png"))
                .unwrap();
        let blocks = blocks(image).await.unwrap();
        assert!(blocks.iter().any(|b| b.text.contains("LYN502518")));
        assert!(blocks
            .iter()
            .all(|b| b.x.is_finite() && b.y.is_finite() && b.width > 0.0 && b.height > 0.0));
    }

    #[tokio::test]
    async fn blank_images_are_successful_reads_without_text() {
        let blank = DynamicImage::ImageRgba8(image::RgbaImage::new(320, 160));
        assert!(read(vec![blank], true).await.unwrap().trim().is_empty());
        assert_eq!(read(Vec::new(), true).await.unwrap(), "");
    }

    #[tokio::test]
    #[ignore = "requires PACKAGING_SAMPLE_DIR; runs the Windows/Linux OCR backend on the four photos"]
    async fn packaging_samples_with_portable_line_boxes() {
        let root = std::env::var("PACKAGING_SAMPLE_DIR").unwrap();
        let mut failures = Vec::new();
        for (file, expected) in [
            ("2026-12-09 08.43.09.jpg", "4244230949"),
            ("2026-12-09 08.44.07.jpg", "4245862632"),
            ("2026-12-09 08.44.14.jpg", "4241269579"),
            ("2026-12-09 08.44.18.jpg", "4239984191"),
        ] {
            let bytes = std::fs::read(std::path::Path::new(&root).join(file)).unwrap();
            let image = crate::artwork::frames::decode(&bytes).unwrap();
            let found = crate::packaging::order_id::read_with(image, blocks)
                .await
                .unwrap();
            println!("portable {file}: {found:?}");
            if found.as_deref() != Ok(expected) {
                failures.push(file);
            }
        }
        assert!(failures.is_empty(), "Failed photos: {failures:?}");
    }

    #[tokio::test]
    async fn system_reader_enables_portable_ocr() {
        use crate::artwork::ocr::{SystemTextReader, TextReader};
        assert!(SystemTextReader.available());
        let image =
            image::load_from_memory(include_bytes!("../../../tests/fixtures/ocr-english.png"))
                .unwrap();
        assert!(SystemTextReader
            .read(vec![image])
            .await
            .unwrap()
            .contains("LYN502518"));
    }

    #[tokio::test]
    #[ignore = "requires PADDLE_MISS_ROOT; reads saved local misses without any upload"]
    async fn shared_engine_reports_saved_misses() {
        let root = PathBuf::from(std::env::var("PADDLE_MISS_ROOT").unwrap());
        let samples: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("samples.json")).unwrap()).unwrap();
        let mut report = Vec::new();
        for m in samples["media"].as_array().unwrap().iter().filter(|m| {
            m["mime_type"] == "image/jpeg"
                && (4087..=4114).contains(&m["message_id"].as_i64().unwrap_or(0))
        }) {
            let path = std::path::Path::new("/Users/user/Workspaces/DragonCorp")
                .join(m["saved"].as_str().unwrap());
            let image = crate::artwork::frames::decode(&std::fs::read(path).unwrap()).unwrap();
            let text = super::super::SystemTextReader
                .read(vec![image])
                .await
                .unwrap();
            println!("PHOTO {} PADDLE {:?}", m["message_id"], text);
            report.push(
                serde_json::json!({"message_id":m["message_id"],"vision":m["text"],"paddle":text}),
            );
        }
        for a in samples["artwork"].as_array().unwrap() {
            let file = root
                .join("artwork")
                .join(format!("{}-full.jpg", a["sha256"].as_str().unwrap()));
            let image = crate::artwork::frames::decode(&std::fs::read(file).unwrap()).unwrap();
            let text = super::super::SystemTextReader
                .read_artwork(vec![image])
                .await
                .unwrap();
            println!("ART {} PADDLE {:?}", a["sub_barcode"], text);
            report.push(
                serde_json::json!({"order":a["sub_barcode"],"vision":a["text"],"paddle":text}),
            );
        }
        std::fs::write(
            root.join("paddle-sample-report.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn text_of_an_older_engine_is_forgotten_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("ocr.sqlite"))
            .await
            .unwrap();
        for sql in [
            "INSERT INTO telegram_chats(account_id,chat_id,kind,title) VALUES(1,2,'group','test')",
            "INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,media_type,mime_type) VALUES('m',1,2,1,'2026-12-09','photo','image/jpeg')",
            "INSERT INTO artwork_texts VALUES ('a', 'old')",
            "INSERT INTO artwork_text_variants VALUES ('a', '[\"old\"]')",
            "INSERT INTO media_texts(media_id,text) VALUES ('m','old')",
            "INSERT INTO artwork_identity_rechecks VALUES ('a','m','old','old','old','[]')",
            "INSERT INTO artwork_confirmations(media_id,sub_barcode,model_version) VALUES('m','chosen-order','old')",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        let count = || async {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM artwork_texts")
                .fetch_one(&db)
                .await
                .unwrap()
        };
        super::super::forget_text_of_older_engine(&db, dir.path())
            .await
            .unwrap();
        assert_eq!(count().await, 0);
        for sql in [
            "SELECT COUNT(*) FROM artwork_text_variants",
            "SELECT COUNT(*) FROM media_texts",
            "SELECT COUNT(*) FROM artwork_identity_rechecks",
        ] {
            let n: i64 = sqlx::query_scalar(sql).fetch_one(&db).await.unwrap();
            assert_eq!(n, 0);
        }
        let selected: String =
            sqlx::query_scalar("SELECT sub_barcode FROM artwork_confirmations WHERE media_id='m'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(selected, "chosen-order");
        sqlx::query("INSERT INTO artwork_texts VALUES ('a', 'fresh')")
            .execute(&db)
            .await
            .unwrap();
        super::super::forget_text_of_older_engine(&db, dir.path())
            .await
            .unwrap();
        assert_eq!(count().await, 1);
    }
}
