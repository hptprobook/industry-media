//! Read the full value of the OrderID row without rewriting the order code.
use crate::artwork::ocr::TextBlock;
use std::collections::BTreeSet;

pub const VERSION: &str = "orderid-full-row-v6";

pub fn valid_code(value: &str) -> bool {
    crate::industry::client::validate_order_code(value, "Mã đơn").is_ok()
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

const LABELS: [&str; 9] = [
    "orderid", "rderid", "derid", "orderld", "rderld", "derld", "orderd", "rderd", "derd",
];

// Only the label is normalized. Never normalize the value following it.
fn inline_value(text: &str) -> Option<&str> {
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        if LABELS.contains(&normalized(&text[..end]).as_str()) {
            let value = text[end..].trim_start_matches([' ', ':', '：']);
            return Some(value);
        }
    }
    None
}

fn label(text: &str) -> bool {
    inline_value(text).is_some()
}

fn geometry(b: &&TextBlock) -> bool {
    [b.x, b.y, b.width, b.height].iter().all(|v| v.is_finite()) && b.width > 0.0 && b.height > 0.0
}
fn usable(b: &&TextBlock) -> bool {
    geometry(b) && b.confidence.is_none_or(|c| c >= 0.7)
}

const UNCLEAR: &str = "Không đọc rõ toàn bộ dòng mã đơn; cần kiểm tra thủ công";

fn row_text(mut row: Vec<&TextBlock>) -> Result<String, &'static str> {
    row.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut kept: Vec<&TextBlock> = Vec::new();
    for b in row {
        if !usable(&b) {
            return Err(UNCLEAR);
        }
        if let Some(previous) = kept.last() {
            if b.x < previous.x + previous.width * 0.8 {
                // Repeated crop observations must agree; do not concatenate duplicates.
                if b.text.trim() == previous.text.trim() {
                    continue;
                }
                return Err(UNCLEAR);
            }
        }
        kept.push(b);
    }
    // A line observation retains all its original internal spaces and punctuation.
    // Word observations are ordered from left to right and separated by a space.
    let value = kept
        .iter()
        .map(|b| b.text.trim())
        .collect::<Vec<_>>()
        .join(" ");
    if valid_code(&value) {
        Ok(value)
    } else {
        Err(UNCLEAR)
    }
}

// Only used to pick the value among neighbouring rows of a tilted photo; any format is accepted.
fn long_number(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_digit())
        .any(|run| run.len() >= 6)
}

fn unique(found: BTreeSet<String>) -> Result<String, &'static str> {
    match found.len() {
        0 => Err(UNCLEAR),
        1 => Ok(found.into_iter().next().unwrap()),
        _ => Err("Có nhiều dòng mã đơn mâu thuẫn; cần chọn thủ công"),
    }
}

pub fn extract(blocks: &[TextBlock]) -> Result<String, &'static str> {
    let mut found = BTreeSet::new();

    let mut labels: Vec<_> = blocks
        .iter()
        .filter(usable)
        .filter(|b| label(&b.text))
        .cloned()
        .collect();
    for a in blocks
        .iter()
        .filter(usable)
        .filter(|b| normalized(&b.text) == "order")
    {
        for b in blocks
            .iter()
            .filter(usable)
            .filter(|b| normalized(&b.text) == "id")
        {
            if b.x >= a.x + a.width
                && b.x - (a.x + a.width) < 0.05
                && (b.y - a.y).abs() <= a.height.max(b.height)
            {
                let mut joined = a.clone();
                joined.text = "OrderID".into();
                joined.width = b.x + b.width - a.x;
                labels.push(joined);
            }
        }
    }
    if labels.is_empty() {
        return Err("Không thấy nhãn OrderID rõ ràng");
    }
    for anchor in labels {
        let value = inline_value(&anchor.text).unwrap_or("");
        if !value.is_empty() {
            found.insert(value.to_owned());
            continue;
        }
        let offset =
            |b: &TextBlock| ((b.y + b.height / 2.0) - (anchor.y + anchor.height / 2.0)).abs();
        // Photograph perspective can tilt the row. Distant barcodes are excluded.
        let near: Vec<_> = blocks
            .iter()
            .filter(geometry)
            .filter(|b| {
                offset(b) <= (2.5 * anchor.height.max(b.height)).max(0.045)
                    && b.x >= anchor.x + anchor.width
                    && b.x - anchor.x <= 0.65
            })
            .collect();
        // Names and addresses above or below can fall inside the tolerance: read only one row.
        let mut seeds: Vec<_> = near
            .iter()
            .copied()
            .filter(|b| long_number(&b.text))
            .collect();
        if seeds.is_empty() {
            seeds.extend(
                near.iter()
                    .copied()
                    .min_by(|a, b| offset(a).total_cmp(&offset(b))),
            );
        }
        if seeds.is_empty() {
            return Err(UNCLEAR);
        }
        for seed in seeds {
            let row = near
                .iter()
                .copied()
                .filter(|b| (b.y - seed.y).abs() <= seed.height.max(b.height) * 0.6)
                .collect();
            found.insert(row_text(row)?);
        }
    }
    unique(found)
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
        .filter(|b| b.text.chars().any(|c| c.is_ascii_digit()) || label(&b.text))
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
    fn only_the_order_id_row_is_read() {
        for code in ["4235978708-ITC", "4233768137-1- ITC", "42359787O8-ITC"] {
            let blocks = [
                block("GENERAL INFORMATION", 0.2, 0.22),
                block("Order ID", 0.2, 0.25),
                block(code, 0.5, 0.25),
                block("John Hancock", 0.5, 0.28),
            ];
            assert_eq!(extract(&blocks).unwrap(), code);
        }
        assert!(extract(&[
            block("GENERAL INFORMATION", 0.3, 0.4),
            block("4235978708-ITC", 0.3, 0.42)
        ])
        .is_err());
    }
    #[test]
    fn low_confidence_or_conflicting_rows_require_review() {
        let mut low = block("4235978708-ITC", 0.5, 0.2);
        low.confidence = Some(0.2);
        assert!(extract(&[block("OrderID", 0.2, 0.2), low]).is_err());
        assert!(extract(&[
            block("OrderID", 0.2, 0.2),
            block("4235978708", 0.5, 0.19),
            block("4245862632", 0.5, 0.22)
        ])
        .is_err());
    }
    #[test]
    fn labels_preserve_the_entire_value() {
        assert_eq!(
            extract(&[block("Order ID: ab-1-  itc", 0.1, 0.2)]).unwrap(),
            "ab-1-  itc"
        );
        assert_eq!(
            extract(&[
                block("Order", 0.1, 0.2),
                block("ID", 0.23, 0.2),
                block("Ab-1 ITC", 0.5, 0.2)
            ])
            .unwrap(),
            "Ab-1 ITC"
        );
        assert_eq!(
            extract(&[
                block("der ID", 0.2, 0.25),
                block("4245862632", 0.5, 0.27),
                block("2892989720", 0.2, 0.8)
            ])
            .unwrap(),
            "4245862632"
        );
    }
    #[test]
    fn validation_does_not_impose_an_order_format() {
        for code in ["a", "4235978708-ITC", "abc / #42", "Ab  cd", "Đơn 17"] {
            assert!(valid_code(code));
        }
        for code in ["", "   ", "abc\n42", "abc\0"] {
            assert!(!valid_code(code));
        }
    }
    #[tokio::test]
    async fn enlarged_row_can_restore_a_missing_label() {
        let image = image::DynamicImage::new_rgb8(800, 1000);
        let mut reads = std::collections::VecDeque::from([
            vec![block("4244230949", 0.5, 0.2)],
            vec![block("OrderID", 0.2, 0.45)],
        ]);
        assert_eq!(
            read_with(image, |_| std::future::ready(Ok(reads
                .pop_front()
                .unwrap_or_default())))
            .await
            .unwrap()
            .unwrap(),
            "4244230949"
        );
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
