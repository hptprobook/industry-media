//! Reads the text printed or engraved in a picture. macOS uses the system Vision framework;
//! other systems use the PP-OCRv6 models installed with the app.

use async_trait::async_trait;
use image::DynamicImage;

#[cfg(any(not(target_os = "macos"), test))]
mod paddle;
#[cfg(any(not(target_os = "macos"), test))]
mod portable;

/// Tells the portable reader where the installer put its models. macOS needs none.
pub fn set_model_dir(resource_dir: &std::path::Path) {
    #[cfg(not(target_os = "macos"))]
    portable::set_model_dir(resource_dir.join("resources/ppocr"));
    #[cfg(target_os = "macos")]
    let _ = resource_dir;
}

/// Text cached from another engine is forgotten once, so the next scan reads it again.
pub async fn forget_text_of_older_engine(
    db: &sqlx::SqlitePool,
    data_dir: &std::path::Path,
) -> Result<(), sqlx::Error> {
    if cfg!(target_os = "macos") {
        return Ok(());
    }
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
    #[cfg(target_os = "macos")]
    {
        tokio::task::spawn_blocking(move || vision::blocks(&image))
            .await
            .map_err(|_| OcrError::Failed)?
    }
    #[cfg(not(target_os = "macos"))]
    {
        portable::blocks(image).await
    }
}

pub struct SystemTextReader;

#[cfg(target_os = "macos")]
#[async_trait]
impl TextReader for SystemTextReader {
    async fn read(&self, images: Vec<DynamicImage>) -> Result<String, OcrError> {
        tokio::task::spawn_blocking(move || {
            let mut lines = Vec::new();
            for image in &images {
                vision::lines(image, &mut lines)?;
            }
            Ok(lines.join("\n"))
        })
        .await
        .map_err(|_| OcrError::Failed)?
    }
}

#[cfg(not(target_os = "macos"))]
#[async_trait]
impl TextReader for SystemTextReader {
    async fn read(&self, images: Vec<DynamicImage>) -> Result<String, OcrError> {
        portable::read(images, true).await
    }

    async fn read_artwork(&self, images: Vec<DynamicImage>) -> Result<String, OcrError> {
        portable::read(images, false).await
    }
}

#[cfg(target_os = "macos")]
mod vision {
    use std::io::Cursor;

    use image::codecs::jpeg::JpegEncoder;
    use image::DynamicImage;
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::AnyObject;
    use objc2::AnyThread;
    use objc2_foundation::{NSArray, NSData, NSDictionary};
    use objc2_vision::{
        VNImageOption, VNImageRequestHandler, VNRecognizeTextRequest, VNRequest,
        VNRequestTextRecognitionLevel,
    };

    use super::OcrError;
    use crate::artwork::cutout::on_white;

    pub fn lines(image: &DynamicImage, out: &mut Vec<String>) -> Result<(), OcrError> {
        out.extend(blocks(image)?.into_iter().map(|b| b.text));
        Ok(())
    }

    pub fn blocks(image: &DynamicImage) -> Result<Vec<super::TextBlock>, OcrError> {
        let mut jpeg = Cursor::new(Vec::new());
        JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&on_white(image))
            .map_err(|_| OcrError::Failed)?;
        autoreleasepool(|_| {
            let data = NSData::with_bytes(jpeg.get_ref());
            let options = NSDictionary::<VNImageOption, AnyObject>::new();
            let handler = VNImageRequestHandler::initWithData_options(
                VNImageRequestHandler::alloc(),
                &data,
                &options,
            );
            let request = VNRecognizeTextRequest::new();
            request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            // Names are not dictionary words; correction would rewrite them.
            request.setUsesLanguageCorrection(false);
            let requests: Retained<NSArray<VNRequest>> =
                NSArray::from_slice(&[request.as_ref() as &VNRequest]);
            handler
                .performRequests_error(&requests)
                .map_err(|_| OcrError::Failed)?;
            let mut out = Vec::new();
            for observation in request.results().into_iter().flatten() {
                if let Some(best) = observation.topCandidates(1).firstObject() {
                    let rect = unsafe { observation.boundingBox() };
                    out.push(super::TextBlock {
                        text: best.string().to_string(),
                        x: rect.origin.x as f32,
                        y: (1.0 - rect.origin.y - rect.size.height) as f32,
                        width: rect.size.width as f32,
                        height: rect.size.height as f32,
                        confidence: Some(best.confidence()),
                    });
                }
            }
            Ok(out)
        })
    }
}
