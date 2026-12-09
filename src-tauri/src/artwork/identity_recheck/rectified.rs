//! Exact single-line recovery when the full artwork detector missed lettering inside a graphic.
use super::{cutout, detail_cache, personalization, signature, TextReader};
use image::DynamicImage;

fn complete_line(blocks: &[super::TextBlock]) -> Option<&super::TextBlock> {
    let mut meaningful = blocks
        .iter()
        .filter(|b| personalization::meaningful(&personalization::tokens(&b.text)));
    let line = meaningful.next()?;
    (meaningful.next().is_none() && line.confidence.is_some_and(|c| c >= 0.85)).then_some(line)
}

fn artwork_omits_text(blocks: &[super::TextBlock]) -> bool {
    !blocks
        .iter()
        .any(|b| personalization::meaningful(&personalization::tokens(&b.text)))
}

pub(super) async fn recover(
    art: &DynamicImage,
    frames: &[DynamicImage],
    reader: &dyn TextReader,
) -> Result<Option<Vec<String>>, String> {
    if cutout::text_panels(art).len() != 1 {
        return Ok(None);
    }
    let raw = super::super::ocr::read_blocks(art.clone())
        .await
        .map_err(|e| e.code().to_string())?;
    // Never replace a name actually detected on the full artwork. This branch only fills a
    // detector omission, including old arc guesses that have no fresh straight text box.
    if !artwork_omits_text(&raw) {
        return Ok(None);
    }
    let Some(design) = cutout::design_view(art) else {
        return Ok(None);
    };
    let blocks = super::super::ocr::read_blocks(design.clone())
        .await
        .map_err(|e| e.code().to_string())?;
    let Some(line) = complete_line(&blocks).cloned() else {
        return Ok(None);
    };
    let expected = signature(&line.text);
    #[cfg(test)]
    eprintln!("RECT REFERENCE {expected:?}");
    if expected.len() != 1 || !personalization::distinctive(&expected) {
        return Ok(None);
    };
    // The full design reading must contain exactly the same complete identity as its detected
    // line. A stale arc guess with no fresh full-artwork box cannot replace this source reading.
    let whole = reader
        .read_artwork(vec![design.clone()])
        .await
        .map_err(|e| e.code().to_string())?;
    if signature(&whole) != expected {
        return Ok(None);
    };
    let model = detail_cache::model().await?;
    let design_features = {
        let model = model.clone();
        let image = design.clone();
        tokio::task::spawn_blocking(move || model.extract(&image))
            .await
            .map_err(|e| e.to_string())??
    };
    for frame in frames {
        let image = frame.clone();
        let records = tokio::task::spawn_blocking(move || cutout::media_view_records(vec![image]))
            .await
            .map_err(|e| e.to_string())?;
        let parts: Vec<_> = records
            .iter()
            .filter(|(_, parent)| parent.is_some())
            .map(|(i, _)| i.clone())
            .collect();
        let subjects = if parts.is_empty() {
            let whole = &records.last().unwrap().0;
            touching_subjects(whole).unwrap_or_else(|| vec![whole.clone()])
        } else {
            parts
        };
        // Every product visible in the separated group must prove the same full name.
        #[cfg(test)]
        eprintln!("RECT SUBJECT COUNT {}", subjects.len());
        for (subject_index, subject) in subjects.into_iter().enumerate() {
            #[cfg(test)]
            if let Some(dir) = std::env::var_os("ANCHOR_DEBUG_DIR") {
                let _ = subject.save(
                    std::path::PathBuf::from(dir)
                        .join(format!("subject-{}-{subject_index}.png", frame.width())),
                );
            }
            let _ = subject_index;
            // Frame crops can be much smaller than a full artwork. Normalize the OCR alignment
            // resolution; the main matching extractor and its evidence remain unchanged.
            let subject = if subject.width().max(subject.height()) < 512 {
                subject.resize(1024, 1024, image::imageops::FilterType::CatmullRom)
            } else {
                subject
            };
            let model = model.clone();
            let reference = design.clone();
            let a = design_features.clone();
            let rectified = tokio::task::spawn_blocking(move || {
                let b = model.extract(&subject)?;
                if let Some(aligned) =
                    super::super::local_features::rectify_for_ocr(&reference, &subject, &a, &b)?
                {
                    return Ok(Some(aligned));
                }
                Ok::<_, String>(None)
            })
            .await
            .map_err(|e| e.to_string())??;
            let Some(rectified) = rectified else {
                #[cfg(test)]
                eprintln!("RECT GEOMETRY FAIL");
                return Ok(None);
            };
            let mut votes = 0;
            for inset in [0.05, 0.075, 0.1, 0.125, 0.15] {
                let top = (line.y + line.height * inset).clamp(0.0, 1.0);
                let bottom = (line.y + line.height * (1.0 - inset)).clamp(top, 1.0);
                let x = (line.x * rectified.width() as f32).max(0.0) as u32;
                let y = (top * rectified.height() as f32) as u32;
                let w = ((line.width * rectified.width() as f32) as u32).min(rectified.width() - x);
                let h = (((bottom - top) * rectified.height() as f32) as u32)
                    .min(rectified.height() - y);
                if w == 0 || h == 0 {
                    continue;
                }
                let crop = rectified.crop_imm(x, y, w, h);
                for scale in [1, 2] {
                    let view = if scale == 1 {
                        crop.clone()
                    } else {
                        crop.resize(w * 2, h * 2, image::imageops::FilterType::CatmullRom)
                    };
                    let read = reader
                        .read_artwork(vec![view])
                        .await
                        .map_err(|e| e.code().to_string())?;
                    #[cfg(test)]
                    eprintln!("RECT READ {inset} x{scale}: {read:?}");
                    if signature(&read) == expected {
                        votes += 1;
                        break;
                    }
                }
                if votes >= 2 {
                    break;
                }
            }
            if votes < 2 {
                return Ok(None);
            };
        }
    }
    Ok((!frames.is_empty()).then_some(expected))
}

/// OCR-only proposals for near-touching repeated objects. A narrow ink valley proposes two
/// crops; both must subsequently align and prove the entire name. A split never proves a match.
fn touching_subjects(image: &DynamicImage) -> Option<Vec<DynamicImage>> {
    let rgb = image.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    let mut best = None;
    for vertical in [true, false] {
        let (length, cross) = if vertical { (w, h) } else { (h, w) };
        for at in length * 3 / 10..length * 7 / 10 {
            let count = (0..cross)
                .filter(|&other| {
                    let (x, y) = if vertical { (at, other) } else { (other, at) };
                    rgb.get_pixel(x, y).0.iter().any(|&c| c < 237)
                })
                .count();
            let share = count as f32 / cross.max(1) as f32;
            if share < 0.18 && best.is_none_or(|(score, _, _)| share < score) {
                best = Some((share, vertical, at));
            }
        }
    }
    let (_, vertical, at) = best?;
    let margin = 4;
    let parts = if vertical {
        vec![
            image.crop_imm(0, 0, (at + margin).min(w), h),
            image.crop_imm(
                at.saturating_sub(margin),
                0,
                w - at.saturating_sub(margin),
                h,
            ),
        ]
    } else {
        vec![
            image.crop_imm(0, 0, w, (at + margin).min(h)),
            image.crop_imm(
                0,
                at.saturating_sub(margin),
                w,
                h - at.saturating_sub(margin),
            ),
        ]
    };
    Some(
        parts
            .into_iter()
            .map(|part| {
                let rgb = part.to_rgb8();
                let (mut x0, mut y0, mut x1, mut y1) = (rgb.width(), rgb.height(), 0, 0);
                for (x, y, p) in rgb.enumerate_pixels() {
                    if p.0.iter().any(|&c| c < 237) {
                        x0 = x0.min(x);
                        y0 = y0.min(y);
                        x1 = x1.max(x + 1);
                        y1 = y1.max(y + 1);
                    }
                }
                if x0 >= x1 || y0 >= y1 {
                    return part;
                }
                let cropped = part.crop_imm(x0, y0, x1 - x0, y1 - y0);
                let mut out = image::RgbImage::from_pixel(
                    cropped.width() + 16,
                    cropped.height() + 16,
                    image::Rgb([255, 255, 255]),
                );
                image::imageops::overlay(&mut out, &cropped.to_rgb8(), 8, 8);
                DynamicImage::ImageRgb8(out)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn block(text: &str, score: f32) -> super::super::TextBlock {
        super::super::TextBlock {
            text: text.into(),
            x: 0.0,
            y: 0.2,
            width: 1.0,
            height: 0.6,
            confidence: Some(score),
        }
    }
    #[test]
    fn a_detected_name_cannot_be_replaced_by_a_crop_guess() {
        assert!(!artwork_omits_text(&[block("Cooper", 0.99)]));
        assert!(!artwork_omits_text(&[block("Coopers", 0.55)]));
        assert!(artwork_omits_text(&[
            block("4 in", 0.99),
            block("X2", 0.99)
        ]));
    }

    #[tokio::test]
    #[ignore = "requires ANCHOR_OCR_TASK; local negative OCR control"]
    async fn wrong_name_reads_cannot_borrow_the_geometric_match() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct WrongName(AtomicUsize);
        #[async_trait::async_trait]
        impl TextReader for WrongName {
            async fn read(
                &self,
                _: Vec<DynamicImage>,
            ) -> Result<String, super::super::super::ocr::OcrError> {
                Ok("Prye".into())
            }
            async fn read_artwork(
                &self,
                _: Vec<DynamicImage>,
            ) -> Result<String, super::super::super::ocr::OcrError> {
                Ok(if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                    "Pryc"
                } else {
                    "Prye"
                }
                .into())
            }
        }
        let root = std::path::PathBuf::from(std::env::var("ANCHOR_OCR_TASK").unwrap());
        let art = super::super::super::frames::decode(
            &std::fs::read(root.join(
                "artwork/1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a.jpg",
            ))
            .unwrap(),
        )
        .unwrap();
        let photo = super::super::super::frames::decode(
            &std::fs::read(root.join("media/4250.jpg")).unwrap(),
        )
        .unwrap();
        assert!(recover(&art, &[photo], &WrongName(AtomicUsize::new(0)))
            .await
            .unwrap()
            .is_none());
    }
    #[test]
    fn an_ink_valley_only_proposes_crops_and_dense_single_subjects_do_not_split() {
        let mut image = image::RgbImage::from_pixel(200, 120, image::Rgb([255, 255, 255]));
        for y in 10..110 {
            for x in (20..80).chain(120..180) {
                image.put_pixel(x, y, image::Rgb([0, 0, 0]));
            }
        }
        let parts = touching_subjects(&DynamicImage::ImageRgb8(image)).unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p.height() >= 100));
        assert!(
            touching_subjects(&DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                200,
                120,
                image::Rgb([0, 0, 0])
            )))
            .is_none()
        );
    }
    #[test]
    fn only_one_confident_complete_identity_can_anchor_rectification() {
        assert!(complete_line(&[block("Pryc", 0.87)]).is_some());
        assert!(complete_line(&[block("Pryc", 0.6)]).is_none());
        assert!(complete_line(&[block("Pryc", 0.99), block("Carter", 0.99)]).is_none());
        assert!(complete_line(&[block("4 in", 0.99)]).is_none());
    }
}
