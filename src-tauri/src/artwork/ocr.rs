//! Reads the text printed or engraved in a picture. macOS uses the system Vision framework;
//! other systems have no reader yet, so their orders are matched by appearance only.

use async_trait::async_trait;
use image::DynamicImage;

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
    fn available(&self) -> bool {
        false
    }

    async fn read(&self, _images: Vec<DynamicImage>) -> Result<String, OcrError> {
        Err(OcrError::Failed)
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
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
    use objc2_vision::{
        VNImageOption, VNImageRequestHandler, VNRecognizeTextRequest, VNRequest,
        VNRequestTextRecognitionLevel,
    };

    use super::OcrError;
    use crate::artwork::cutout::on_white;

    pub fn lines(image: &DynamicImage, out: &mut Vec<String>) -> Result<(), OcrError> {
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
            for observation in request.results().into_iter().flatten() {
                let best: Option<Retained<NSString>> = observation
                    .topCandidates(1)
                    .firstObject()
                    .map(|c| c.string());
                out.extend(best.map(|s| s.to_string()));
            }
            Ok(())
        })
    }
}
