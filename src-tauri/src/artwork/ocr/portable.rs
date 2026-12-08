//! Offline Latin OCR. Model bytes live in the executable, independent of the current directory.
use std::sync::{Mutex, OnceLock};

use image::DynamicImage;
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
use rten::Model;

use super::OcrError;
use crate::artwork::cutout::on_white;

const MAX_SIDE: u32 = 2048;
static ENGINE: OnceLock<Result<Mutex<OcrEngine>, OcrError>> = OnceLock::new();
// Wait asynchronously before entering the blocking pool, even if several callers request OCR.
static READER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn engine() -> Result<&'static Mutex<OcrEngine>, OcrError> {
    ENGINE
        .get_or_init(|| {
            let load = || {
                let detection = Model::load_static_slice(include_bytes!(
                    "../../../resources/ocrs/text-detection.onnx"
                ))?;
                let recognition = Model::load_static_slice(include_bytes!(
                    "../../../resources/ocrs/text-recognition.onnx"
                ))?;
                OcrEngine::new(OcrEngineParams {
                    detection_model: Some(detection),
                    recognition_model: Some(recognition),
                    ..Default::default()
                })
                .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })
            };
            load().map(Mutex::new).map_err(|error| {
                tracing::warn!(%error, "portable OCR model initialization failed");
                OcrError::Failed
            })
        })
        .as_ref()
        .map_err(|error| *error)
}

pub(super) async fn read(images: Vec<DynamicImage>) -> Result<String, OcrError> {
    if images.is_empty() {
        return Ok(String::new());
    }
    let _one = READER.lock().await;
    tokio::task::spawn_blocking(move || {
        let engine = engine()?.lock().map_err(|_| OcrError::Failed)?;
        let mut texts = Vec::with_capacity(images.len());
        for image in images {
            if image.width() == 0 || image.height() == 0 {
                return Err(OcrError::Failed);
            }
            let bounded = if image.width().max(image.height()) > MAX_SIDE {
                image.thumbnail(MAX_SIDE, MAX_SIDE)
            } else {
                image
            };
            let rgb = on_white(&bounded);
            let source = ImageSource::from_bytes(rgb.as_raw(), rgb.dimensions())
                .map_err(|_| OcrError::Failed)?;
            let input = engine.prepare_input(source).map_err(|_| OcrError::Failed)?;
            let text = engine.get_text(&input).map_err(|_| OcrError::Failed)?;
            if !text.trim().is_empty() {
                texts.push(text);
            }
        }
        Ok(texts.join("\n"))
    })
    .await
    .map_err(|_| OcrError::Failed)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bundled_models_read_english_and_an_order_code_offline() {
        let image =
            image::load_from_memory(include_bytes!("../../../tests/fixtures/ocr-english.png"))
                .unwrap();
        let text = read(vec![image]).await.unwrap().to_uppercase();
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
    async fn blank_images_are_successful_reads_without_text() {
        let blank = DynamicImage::ImageRgba8(image::RgbaImage::new(320, 160));
        assert!(read(vec![blank]).await.unwrap().trim().is_empty());
        assert_eq!(read(Vec::new()).await.unwrap(), "");
    }

    #[cfg(not(target_os = "macos"))]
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
}
