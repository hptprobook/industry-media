//! Identify the value of the OrderID row, never the first arbitrary number in an image.
use std::collections::BTreeSet;

/// Readings left by the removed local OCR. Their codes still count.
pub const LOCAL_VERSION: &str = "orderid-row-v3";
/// Marks a photo the AI has read, so it is not paid for twice.
pub const AI_VERSION: &str = "orderid-ai-v2";

pub fn is_read(version: Option<&str>) -> bool {
    matches!(version, Some(LOCAL_VERSION | AI_VERSION))
}

/// What may be sent to Industry, including a code typed by hand with a suffix.
pub fn valid_code(value: &str) -> bool {
    crate::industry::client::validate_order_code(value, "Mã đơn").is_ok()
}

/// A value the AI copied, kept as printed with its suffix; only spaces and edge punctuation go.
fn as_printed(value: &str) -> Option<String> {
    let joined: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    let code = joined.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let plausible = code.len() <= 40
        && code.bytes().filter(u8::is_ascii_digit).count() >= 6
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    plausible.then(|| code.to_string())
}

/// The order number the AI read from the OrderID row.
pub fn from_ai(label_found: bool, values: &[String]) -> Result<String, &'static str> {
    if !label_found {
        return Err("Không thấy nhãn OrderID rõ ràng");
    }
    let found: BTreeSet<_> = values.iter().filter_map(|v| as_printed(v)).collect();
    match found.len() {
        0 => Err("Không đọc được mã tại dòng OrderID"),
        1 => Ok(found.into_iter().next().unwrap_or_default()),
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

/// The text read in the boxed part, without spaces or a leading label.
pub fn all_text(read: &str) -> String {
    let text: String = read.chars().filter(|c| !c.is_whitespace()).collect();
    match text.get(..7) {
        Some(head) if head.eq_ignore_ascii_case("orderid") => text[7..]
            .trim_start_matches([':', '：', '#', '.', '-'])
            .to_owned(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_values_are_kept_as_printed() {
        let values = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            from_ai(true, &values(&["4271977225-2"])).unwrap(),
            "4271977225-2"
        );
        assert_eq!(
            from_ai(true, &values(&["LYN 502533."])).unwrap(),
            "LYN502533"
        );
        assert!(from_ai(false, &values(&["4245862632"])).is_err());
        assert!(from_ai(true, &values(&["53202"])).is_err());
        assert!(from_ai(true, &values(&["4245862632", "4244230949"])).is_err());
    }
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
    fn a_boxed_part_loses_its_spaces_and_leading_label() {
        assert_eq!(all_text("Order ID: LYN 502533\n-SKU"), "LYN502533-SKU");
        assert_eq!(all_text("4271977225-2"), "4271977225-2");
    }
}
