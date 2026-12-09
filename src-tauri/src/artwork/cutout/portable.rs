//! Conservative background removal for plain/uneven studio backgrounds, without an OS API or
//! model. It does not infer which object is the product in a busy scene; uncertain masks are
//! rejected, and the caller keeps the original picture in every case.

use image::DynamicImage;

use super::{main_parts, on_white, product_only};

const MAX_SIDE: u32 = 640;
const BORDER_SHARE: f32 = 0.65;
const CLUSTER_DISTANCE: u8 = 40;
const MIN_SUBJECT: f32 = 0.03;
const MAX_SUBJECT: f32 = 0.85;
const MAX_BORDER_SUBJECT: f32 = 0.12;

fn distance(a: [u8; 3], b: [u8; 3]) -> u8 {
    (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0)
}

fn median(pixels: &[[u8; 3]]) -> [u8; 3] {
    std::array::from_fn(|c| {
        let mut values: Vec<_> = pixels.iter().map(|p| p[c]).collect();
        values.sort_unstable();
        values[values.len() / 2]
    })
}

/// A dominant border colour and its tolerance, allowing mild lighting/shadow differences.
/// Multi-colour clutter around the frame is deliberately not a background model.
fn background(border: &[[u8; 3]]) -> Option<([u8; 3], u8)> {
    let mut histogram = [0usize; 4096];
    for [r, g, b] in border {
        let bin = (usize::from(r >> 4) << 8) | (usize::from(g >> 4) << 4) | usize::from(b >> 4);
        histogram[bin] += 1;
    }
    let bin = (0..histogram.len()).max_by_key(|&i| histogram[i])?;
    let peak = [
        ((bin >> 8) * 16 + 8) as u8,
        (((bin >> 4) & 15) * 16 + 8) as u8,
        ((bin & 15) * 16 + 8) as u8,
    ];
    let cluster: Vec<_> = border
        .iter()
        .copied()
        .filter(|&p| distance(p, peak) <= CLUSTER_DISTANCE)
        .collect();
    if cluster.is_empty() || (cluster.len() as f32 / border.len() as f32) < BORDER_SHARE {
        return None;
    }
    let colour = median(&cluster);
    let mut distances: Vec<_> = cluster.iter().map(|&p| distance(p, colour)).collect();
    distances.sort_unstable();
    let tolerance = distances[(distances.len() - 1) * 9 / 10]
        .saturating_add(12)
        .clamp(18, 52);
    Some((colour, tolerance))
}

pub(super) fn view(image: &DynamicImage) -> Option<DynamicImage> {
    if image.width() < 8 || image.height() < 8 {
        return None;
    }
    // The embedding input is 224px; bounded working images also keep video frame processing cheap.
    let small = if image.width() > MAX_SIDE || image.height() > MAX_SIDE {
        image.thumbnail(MAX_SIDE, MAX_SIDE)
    } else {
        image.clone()
    };
    let picture = on_white(&small);
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let pixels: Vec<_> = picture.pixels().map(|p| p.0).collect();
    let border_indices: Vec<_> = (0..pixels.len())
        .filter(|&at| {
            let (x, y) = (at % width, at / width);
            x == 0 || y == 0 || x + 1 == width || y + 1 == height
        })
        .collect();
    let border: Vec<_> = border_indices.iter().map(|&at| pixels[at]).collect();
    let (colour, tolerance) = background(&border)?;
    let mut removed = vec![false; pixels.len()];
    let mut seen = vec![false; pixels.len()];
    let mut stack = border_indices.clone();
    while let Some(at) = stack.pop() {
        if seen[at] {
            continue;
        }
        seen[at] = true;
        if distance(pixels[at], colour) > tolerance {
            continue;
        }
        removed[at] = true;
        let (x, y) = (at % width, at / width);
        if x > 0 {
            stack.push(at - 1);
        }
        if x + 1 < width {
            stack.push(at + 1);
        }
        if y > 0 {
            stack.push(at - width);
        }
        if y + 1 < height {
            stack.push(at + width);
        }
    }
    let foreground: Vec<_> = removed.iter().map(|&b| !b).collect();
    let share = foreground.iter().filter(|&&kept| kept).count() as f32 / pixels.len() as f32;
    let border_share = border_indices.iter().filter(|&&at| foreground[at]).count() as f32
        / border_indices.len() as f32;
    if !(MIN_SUBJECT..=MAX_SUBJECT).contains(&share) || border_share > MAX_BORDER_SUBJECT {
        return None;
    }
    let (mask, _) = main_parts(&picture, &foreground, false);
    product_only(&picture, &mask, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn removes_an_uneven_plain_background_and_preserves_product_colours() {
        let mut picture = RgbImage::from_fn(100, 100, |_, y| {
            let shade = 190 + (y / 10) as u8;
            Rgb([shade, shade, shade])
        });
        for y in 20..80 {
            for x in 25..75 {
                picture.put_pixel(x, y, Rgb([10, 80, 140]));
            }
        }
        let image = DynamicImage::ImageRgb8(picture);
        let cut = view(&image).unwrap().to_rgb8();
        assert_eq!(cut.dimensions(), (50, 60));
        assert_eq!(*cut.get_pixel(10, 10), Rgb([10, 80, 140]));
        assert_eq!(image.width(), 100);
    }

    #[test]
    fn rejects_blank_tiny_and_busy_pictures() {
        let blank = DynamicImage::ImageRgb8(RgbImage::from_pixel(100, 100, Rgb([200, 200, 200])));
        assert!(view(&blank).is_none());
        let tiny = DynamicImage::ImageRgb8(RgbImage::from_pixel(1, 1, Rgb([0, 0, 0])));
        assert!(view(&tiny).is_none());
        let busy = DynamicImage::ImageRgb8(RgbImage::from_fn(100, 100, |x, y| {
            if (x + y) % 2 == 0 {
                Rgb([20, 40, 60])
            } else {
                Rgb([200, 180, 160])
            }
        }));
        assert!(view(&busy).is_none());
    }

    #[test]
    fn removed_pixels_inside_the_subject_box_become_white() {
        let mut picture = RgbImage::from_pixel(100, 100, Rgb([180, 180, 180]));
        for y in 20..80 {
            for x in 20..80 {
                if x < 35 || y > 65 {
                    picture.put_pixel(x, y, Rgb([20, 20, 20]));
                }
            }
        }
        let cut = view(&DynamicImage::ImageRgb8(picture)).unwrap().to_rgb8();
        assert_eq!(*cut.get_pixel(40, 10), Rgb([255, 255, 255]));
        assert_eq!(*cut.get_pixel(5, 10), Rgb([20, 20, 20]));
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn windows_and_linux_photo_view_use_the_portable_remover() {
        let mut picture = RgbImage::from_pixel(100, 100, Rgb([220, 220, 220]));
        for y in 20..80 {
            for x in 20..80 {
                picture.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        assert!(super::super::photo_view(&DynamicImage::ImageRgb8(picture)).is_some());
    }
}
