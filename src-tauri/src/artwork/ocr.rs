//! Reads printed or engraved lettering with the bundled PP-OCRv6 models on every platform.

use async_trait::async_trait;
use image::DynamicImage;

mod paddle;
mod portable;

/// Tells the reader where this platform's app bundle installed its models.
pub fn set_model_dir(resource_dir: &std::path::Path) {
    portable::set_model_dir(resource_dir.join("resources/ppocr"));
}

/// Text cached from another engine is forgotten once, so the next scan reads it again.
pub async fn forget_text_of_older_engine(
    db: &sqlx::SqlitePool,
    data_dir: &std::path::Path,
) -> Result<(), sqlx::Error> {
    forget_text(db, &data_dir.join("ocr-engine"), "ppocrv6-medium-curves").await
}

async fn forget_text(
    db: &sqlx::SqlitePool,
    marker: &std::path::Path,
    engine: &str,
) -> Result<(), sqlx::Error> {
    if std::fs::read_to_string(marker).is_ok_and(|current| current == engine) {
        return Ok(());
    }
    let mut change = db.begin().await?;
    sqlx::query("DELETE FROM artwork_identity_rechecks")
        .execute(&mut *change)
        .await?;
    sqlx::query("DELETE FROM artwork_text_variants")
        .execute(&mut *change)
        .await?;
    sqlx::query("DELETE FROM artwork_texts")
        .execute(&mut *change)
        .await?;
    sqlx::query("DELETE FROM media_texts")
        .execute(&mut *change)
        .await?;
    change.commit().await?;
    // Without the marker the text is only read once more at the next start.
    if let Err(error) = std::fs::write(marker, engine) {
        tracing::warn!(%error, "cannot remember the OCR engine");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OcrError {
    Failed,
}

impl OcrError {
    pub fn code(self) -> &'static str {
        "ARTWORK_OCR_FAILED"
    }
}

#[async_trait]
pub trait TextReader: Send + Sync {
    fn available(&self) -> bool {
        true
    }

    /// The text of every picture, one line per recognised piece. Empty when there is none.
    async fn read(&self, images: Vec<DynamicImage>) -> Result<String, OcrError>;

    /// The same for artwork, which is drawn cleanly: doubtful lines are not read a second time,
    /// since a second guess would count as one more word to find.
    async fn read_artwork(&self, images: Vec<DynamicImage>) -> Result<String, OcrError> {
        self.read(images).await
    }
}

/// OCR geometry in normalized image coordinates, origin at top-left.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TextBlock {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub confidence: Option<f32>,
}

pub async fn read_blocks(image: DynamicImage) -> Result<Vec<TextBlock>, OcrError> {
    portable::blocks(image).await
}

pub struct SystemTextReader;

#[async_trait]
impl TextReader for SystemTextReader {
    async fn read(&self, images: Vec<DynamicImage>) -> Result<String, OcrError> {
        portable::read(images, true).await
    }

    async fn read_artwork(&self, images: Vec<DynamicImage>) -> Result<String, OcrError> {
        portable::read(images, false).await
    }
}
