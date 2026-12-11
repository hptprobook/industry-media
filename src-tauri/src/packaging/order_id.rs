//! Identify the value of the OrderID row, never the first arbitrary number in an image.
use crate::artwork::ocr::TextBlock;
use std::collections::BTreeSet;

pub const VERSION: &str = "orderid-row-v3";

/// What may be sent to Industry, including a code typed by hand with a suffix.
pub fn valid_code(value: &str) -> bool {
    crate::industry::client::validate_order_code(value, "Mã đơn").is_ok()
}

/// What the reader accepts from a photo: ten digits, or a short prefix followed by digits.
fn looks_like_code(value: &str) -> bool {
    if value.len() == 10 && value.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let prefix = value
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic())
        .count();
    (2..=6).contains(&prefix)
        && (6..=16).contains(&(value.len().saturating_sub(prefix)))
        && value[prefix..].bytes().all(|b| b.is_ascii_digit())
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

// Only label glyph confusion is tolerated; order-code digits are never rewritten.
const LABELS: [&str; 9] = [
    "orderid", "rderid", "derid", "orderld", "rderld", "derld", "orderd", "rderd", "derd",
];

fn label(text: &str) -> bool {
    LABELS.iter().any(|p| {
        let n = normalized(text);
        n == *p || n.strip_prefix(p).is_some_and(looks_like_code)
    })
}

fn codes(text: &str) -> Vec<String> {
    let mut result: Vec<_> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| looks_like_code(s))
        .map(str::to_uppercase)
        .collect();
    let n = normalized(text);
    for prefix in LABELS {
        if let Some(value) = n.strip_prefix(prefix).filter(|s| looks_like_code(s)) {
            result.push(value.to_uppercase());
        }
    }
    result
}

/// Return a single row value or a stable reason that keeps the photo for manual review.
pub fn extract(blocks: &[TextBlock]) -> Result<String, &'static str> {
    let usable = |b: &&TextBlock| {
        b.confidence.is_none_or(|c| c >= 0.7)
            && [b.x, b.y, b.width, b.height].iter().all(|v| v.is_finite())
            && b.width > 0.0
            && b.height > 0.0
    };
    let mut anchors: Vec<TextBlock> = blocks
        .iter()
        .filter(usable)
        .filter(|b| label(&b.text))
        .cloned()
        .collect();
    // Portable OCR exposes words, while Vision usually exposes the whole label line.
    for a in blocks
        .iter()
        .filter(usable)
        .filter(|b| ["order", "rder", "der"].contains(&normalized(&b.text).as_str()))
    {
        for b in blocks
            .iter()
            .filter(usable)
            .filter(|b| normalized(&b.text) == "id")
        {
            if b.x >= a.x
                && b.x - (a.x + a.width) < 0.05
                && (b.y - a.y).abs() <= a.height.max(b.height)
            {
                let mut joined = a.clone();
                joined.text = "OrderID".into();
                joined.width = b.x + b.width - a.x;
                anchors.push(joined);
            }
        }
    }
    if anchors.is_empty() {
        return Err("Không thấy nhãn OrderID rõ ràng");
    }
    let mut found = BTreeSet::new();
    for anchor in &anchors {
        for c in codes(&anchor.text) {
            found.insert(c);
        }
        for b in blocks.iter().filter(usable) {
            // Photograph perspective can tilt the row. Distant barcodes are excluded.
            let same_row = ((b.y + b.height / 2.0) - (anchor.y + anchor.height / 2.0)).abs()
                <= (2.5 * anchor.height.max(b.height)).max(0.045);
            if same_row && b.x >= anchor.x + anchor.width * 0.5 && b.x - anchor.x <= 0.65 {
                found.extend(codes(&b.text));
            }
        }
    }
    match found.len() {
        0 => Err("Không đọc được mã tại dòng OrderID"),
        1 => Ok(found.into_iter().next().unwrap()),
        _ => Err("Có nhiều mã tại dòng OrderID; cần chọn thủ công"),
    }
}

/// A corner of the part the user boxed, as fractions of the photo's width and height.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct Corner {
    pub x: f32,
    pub y: f32,
}

/// The boxed part, straightened, enlarged and framed in white: text touching the edges is often
/// missed. Corners go top-left, top-right, bottom-right, bottom-left and may be skewed to follow a
/// label photographed at an angle.
pub fn crop(image: &image::DynamicImage, corners: [Corner; 4]) -> Option<image::DynamicImage> {
    use imageproc::geometric_transformations::{warp_into, Border, Interpolation, Projection};
    const SIDE: f32 = 1280.0;
    const MARGIN: u32 = 64;
    if !corners.iter().all(|c| c.x.is_finite() && c.y.is_finite()) {
        return None;
    }
    let (iw, ih) = (image.width() as f32, image.height() as f32);
    let quad = corners.map(|c| (c.x.clamp(0.0, 1.0) * iw, c.y.clamp(0.0, 1.0) * ih));
    // Every turn must go the same way, or the sides cross and there is nothing to straighten.
    let convex = (0..4).all(|i| {
        let (a, b, c) = (quad[i], quad[(i + 1) % 4], quad[(i + 2) % 4]);
        (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0) > 0.0
    });
    let side = |a: usize, b: usize| (quad[a].0 - quad[b].0).hypot(quad[a].1 - quad[b].1);
    let width = side(0, 1).max(side(3, 2));
    let height = side(0, 3).max(side(1, 2));
    if !convex || width < 8.0 || height < 8.0 {
        return None;
    }
    let scale = SIDE / width.max(height);
    let (width, height) = ((width * scale).round(), (height * scale).round().max(1.0));
    let straight = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
    let projection = Projection::from_control_points(quad, straight)?;
    let white = image::Rgb([255, 255, 255]);
    let mut part = image::RgbImage::new(width as u32, height as u32);
    warp_into(
        &image.to_rgb8(),
        projection,
        Interpolation::Bicubic,
        Border::Replicate,
        &mut part,
    );
    let mut framed =
        image::RgbImage::from_pixel(part.width() + 2 * MARGIN, part.height() + 2 * MARGIN, white);
    image::imageops::overlay(&mut framed, &part, MARGIN.into(), MARGIN.into());
    Some(framed.into())
}

/// Every character read in the boxed part, line by line, without spaces or a leading label.
pub fn all_text(mut blocks: Vec<TextBlock>) -> String {
    blocks.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut lines: Vec<Vec<TextBlock>> = Vec::new();
    for block in blocks {
        match lines.last_mut() {
            Some(line) if block.y < line[0].y + line[0].height / 2.0 => line.push(block),
            _ => lines.push(vec![block]),
        }
    }
    let mut text = String::new();
    for mut line in lines {
        line.sort_by(|a, b| a.x.total_cmp(&b.x));
        for block in line {
            text.extend(block.text.chars().filter(|c| !c.is_whitespace()));
        }
    }
    if text
        .get(..7)
        .is_some_and(|head| head.eq_ignore_ascii_case("orderid"))
    {
        text = text[7..]
            .trim_start_matches([':', '：', '#', '.', '-'])
            .to_owned();
    }
    text
}

/// Re-read a bounded strip around candidate rows when small labels were missed.
/// New observations are merged with the original ones: conflicting codes stay ambiguous.
pub(crate) async fn read_with<F, Fut>(
    image: image::DynamicImage,
    mut reader: F,
) -> Result<Result<String, &'static str>, crate::artwork::ocr::OcrError>
where
    F: FnMut(image::DynamicImage) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<TextBlock>, crate::artwork::ocr::OcrError>>,
{
    let mut blocks = reader(image.clone()).await?;
    let first = extract(&blocks);
    if first.is_ok() {
        return Ok(first);
    }
    let candidates: Vec<_> = blocks
        .iter()
        .filter(|b| !codes(&b.text).is_empty() || label(&b.text))
        .take(8)
        .cloned()
        .collect();
    let (iw, ih) = (image.width() as f32, image.height() as f32);
    if iw == 0.0 || ih == 0.0 {
        return Ok(first);
    }
    for b in candidates {
        if ![b.x, b.y, b.width, b.height].iter().all(|v| v.is_finite()) {
            continue;
        }
        let margin = (b.height * 3.0).max(0.05);
        let left = ((b.x - 0.65).max(0.0) * iw).floor() as u32;
        let top = ((b.y - margin).max(0.0) * ih).floor() as u32;
        let extra_right = if label(&b.text) { 0.65 } else { 0.05 };
        let right = ((b.x + b.width + extra_right).min(1.0) * iw).ceil() as u32;
        let bottom = ((b.y + b.height + margin).min(1.0) * ih).ceil() as u32;
        if right <= left || bottom <= top || right > image.width() || bottom > image.height() {
            continue;
        }
        let (width, height) = (right - left, bottom - top);
        let crop = image.crop_imm(left, top, width, height).resize(
            2048,
            2048,
            image::imageops::FilterType::CatmullRom,
        );
        for mut word in reader(crop).await? {
            word.x = (left as f32 + word.x * width as f32) / iw;
            word.y = (top as f32 + word.y * height as f32) / ih;
            word.width *= width as f32 / iw;
            word.height *= height as f32 / ih;
            blocks.push(word);
        }
    }
    Ok(extract(&blocks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skewed_box_is_straightened_and_crossed_sides_are_refused() {
        // Black above the slanted line from (0, 20) to (100, 40), white below it.
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(100, 100, |x, y| {
            image::Rgb([if y < 20 + x / 5 { 0 } else { 255 }; 3])
        }));
        let at = |x: f32, y: f32| Corner { x, y };
        let (tl, tr, br, bl) = (at(0.1, 0.25), at(0.9, 0.41), at(0.9, 0.6), at(0.1, 0.44));
        let straight = crop(&image, [tl, tr, br, bl]).unwrap().to_rgb8();
        // The whole box lies below the line, so straightened it is white from end to end.
        let middle = straight.height() / 2;
        for x in [80, straight.width() / 2, straight.width() - 80] {
            assert_eq!(straight.get_pixel(x, middle).0, [255; 3]);
        }
        assert!(crop(&image, [tl, br, tr, bl]).is_none());
    }

    #[test]
    fn a_boxed_part_gives_all_its_characters_in_reading_order() {
        let blocks = vec![
            block("-SKU", 0.5, 0.401),
            block("Order ID: LYN 502533", 0.1, 0.4),
        ];
        assert_eq!(all_text(blocks), "LYN502533-SKU");
    }
    fn block(text: &str, x: f32, y: f32) -> TextBlock {
        TextBlock {
            text: text.into(),
            x,
            y,
            width: 0.12,
            height: 0.012,
            confidence: Some(0.99),
        }
    }
    #[test]
    fn row_geometry_ignores_another_ten_digit_number_and_refuses_ambiguity() {
        let mut b = vec![
            block("2892989720", 0.2, 0.8),
            block("der ID", 0.2, 0.25),
            block("4245862632", 0.5, 0.27),
        ];
        assert_eq!(extract(&b).unwrap(), "4245862632");
        b.push(block("4244230949", 0.65, 0.27));
        assert!(extract(&b).is_err());
        assert!(extract(&[block("4245862632", 0.5, 0.27)]).is_err());
    }
    #[test]
    fn split_and_inline_labels_work_but_low_confidence_and_wrong_lengths_do_not() {
        assert_eq!(
            extract(&[
                block("Order", 0.1, 0.2),
                block("ID", 0.23, 0.2),
                block("4241269579", 0.5, 0.2)
            ])
            .unwrap(),
            "4241269579"
        );
        assert_eq!(
            extract(&[block("Order ID: 4239984191", 0.1, 0.2)]).unwrap(),
            "4239984191"
        );
        let mut low = block("4241269579", 0.5, 0.2);
        low.confidence = Some(0.2);
        assert!(extract(&[block("OrderID", 0.1, 0.2), low]).is_err());
        assert_eq!(
            extract(&[block("derD", 0.1, 0.2), block("4241269579", 0.5, 0.2)]).unwrap(),
            "4241269579"
        );
        assert!(!looks_like_code("424126957"));
        assert!(!looks_like_code("42412695791"));
        assert!(looks_like_code("LYN502518"));
    }
    #[tokio::test]
    async fn enlarged_row_restores_a_label_without_overriding_conflicting_codes() {
        let image = image::DynamicImage::new_rgb8(800, 1000);
        let mut reads = std::collections::VecDeque::from([
            vec![block("4244230949", 0.5, 0.2)],
            vec![block("OrderID", 0.2, 0.45)],
        ]);
        assert_eq!(
            read_with(image.clone(), |_| std::future::ready(Ok(reads
                .pop_front()
                .unwrap_or_default())))
            .await
            .unwrap()
            .unwrap(),
            "4244230949"
        );
        let mut reads = std::collections::VecDeque::from([vec![
            block("OrderID", 0.1, 0.2),
            block("4244230949", 0.5, 0.2),
            block("4245862632", 0.65, 0.2),
        ]]);
        assert!(read_with(image, |_| std::future::ready(Ok(reads
            .pop_front()
            .unwrap_or_default())))
        .await
        .unwrap()
        .is_err());
    }
    #[tokio::test]
    #[ignore = "requires PACKAGING_SAMPLE_DIR pointing at the four user-provided photos"]
    async fn real_samples_use_the_system_ocr_and_choose_the_order_row() {
        let root = std::env::var("PACKAGING_SAMPLE_DIR").unwrap();
        for (file, expected) in [
            ("2026-12-09 08.43.09.jpg", "4244230949"),
            ("2026-12-09 08.44.07.jpg", "4245862632"),
            ("2026-12-09 08.44.14.jpg", "4241269579"),
            ("2026-12-09 08.44.18.jpg", "4239984191"),
        ] {
            let bytes = std::fs::read(std::path::Path::new(&root).join(file)).unwrap();
            let image = crate::artwork::frames::decode(&bytes).unwrap();
            let blocks = crate::artwork::ocr::read_blocks(image).await.unwrap();
            println!("{file}: {:?}", extract(&blocks));
            assert_eq!(extract(&blocks).unwrap(), expected, "{file}: {blocks:?}");
        }
    }
}
