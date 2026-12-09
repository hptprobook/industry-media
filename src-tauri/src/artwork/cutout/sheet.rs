//! Split flat design sheets at broad empty gutters, keeping each panel's original background.
//! No fixed halfway crop: uncertain or single-object sheets yield no extra panels.
use image::DynamicImage;

use super::{on_white, BACKGROUND_TOLERANCE, FLAT_BORDER};

const MAX_SIDE: u32 = 640;
const MAX_PANELS: usize = 4;
#[derive(Clone, Copy)]
struct Rect {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}
impl Rect {
    fn width(self) -> usize {
        self.right - self.left
    }
    fn height(self) -> usize {
        self.bottom - self.top
    }
}

pub(super) fn views(image: &DynamicImage) -> Vec<DynamicImage> {
    let small = image.thumbnail(MAX_SIDE, MAX_SIDE);
    let rgb = on_white(&small);
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    if w < 64 || h < 64 {
        return Vec::new();
    }
    let border: Vec<_> = rgb
        .enumerate_pixels()
        .filter(|(x, y, _)| *x == 0 || *y == 0 || *x as usize == w - 1 || *y as usize == h - 1)
        .map(|(_, _, p)| p.0)
        .collect();
    let background: [u8; 3] = std::array::from_fn(|c| {
        let mut values: Vec<_> = border.iter().map(|p| p[c]).collect();
        values.sort_unstable();
        values[values.len() / 2]
    });
    let differs = |p: &[u8; 3]| (0..3).any(|c| p[c].abs_diff(background[c]) > BACKGROUND_TOLERANCE);
    if border.iter().filter(|p| !differs(p)).count() as f32 / (border.len() as f32) < FLAT_BORDER {
        return Vec::new();
    }
    let ink: Vec<bool> = rgb.pixels().map(|p| differs(&p.0)).collect();
    // Require substantial ink and extent on both sides, so dimensions/labels cannot form panels.
    let substantial = |r: Rect| {
        let (mut left, mut top, mut right, mut bottom, mut count) = (w, h, 0, 0, 0usize);
        for y in r.top..r.bottom {
            for x in r.left..r.right {
                if ink[y * w + x] {
                    count += 1;
                    left = left.min(x);
                    right = right.max(x + 1);
                    top = top.min(y);
                    bottom = bottom.max(y + 1);
                }
            }
        }
        count >= w * h / 100
            && right.saturating_sub(left) >= w * 15 / 100
            && bottom.saturating_sub(top) >= h * 20 / 100
    };
    let split = |r: Rect| {
        let mut best = None;
        let mut score = 0.0f32;
        for vertical in [true, false] {
            let length = if vertical { r.width() } else { r.height() };
            let cross = if vertical { r.height() } else { r.width() };
            let mut start = None;
            for at in 0..=length {
                let blank = at < length
                    && (0..cross)
                        .filter(|&other| {
                            let (x, y) = if vertical {
                                (r.left + at, r.top + other)
                            } else {
                                (r.left + other, r.top + at)
                            };
                            ink[y * w + x]
                        })
                        .count()
                        <= cross / 1000;
                if blank {
                    start.get_or_insert(at);
                    continue;
                }
                if let Some(from) = start.take() {
                    let share = (at - from) as f32 / length as f32;
                    let middle = (from + at) / 2;
                    if share < 0.08 || middle < length / 5 || middle > length * 4 / 5 {
                        continue;
                    }
                    let (a, b) = if vertical {
                        (
                            Rect {
                                right: r.left + middle,
                                ..r
                            },
                            Rect {
                                left: r.left + middle,
                                ..r
                            },
                        )
                    } else {
                        (
                            Rect {
                                bottom: r.top + middle,
                                ..r
                            },
                            Rect {
                                top: r.top + middle,
                                ..r
                            },
                        )
                    };
                    if share > score && substantial(a) && substantial(b) {
                        score = share;
                        best = Some((a, b));
                    }
                }
            }
        }
        best
    };
    let mut panels = vec![Rect {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    }];
    let mut at = 0;
    while at < panels.len() && panels.len() < MAX_PANELS {
        if let Some((a, b)) = split(panels[at]) {
            panels[at] = a;
            panels.insert(at + 1, b);
        } else {
            at += 1;
        }
    }
    if panels.len() < 2 {
        return Vec::new();
    }
    panels
        .into_iter()
        .filter_map(|r| {
            let x0 = r.left as u32 * image.width() / w as u32;
            let y0 = r.top as u32 * image.height() / h as u32;
            let x1 = r.right as u32 * image.width() / w as u32;
            let y1 = r.bottom as u32 * image.height() / h as u32;
            (x1 - x0 >= 64 && y1 - y0 >= 64).then(|| image.crop_imm(x0, y0, x1 - x0, y1 - y0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    fn sheet(vertical: bool) -> DynamicImage {
        let mut image = RgbImage::from_pixel(400, 400, Rgb([170, 170, 170]));
        for y in 50..350 {
            for x in 40..145 {
                image.put_pixel(x, y, Rgb([230, 10, 10]));
            }
        }
        for y in 50..350 {
            for x in 245..360 {
                image.put_pixel(x, y, Rgb([10, 20, 230]));
            }
        }
        let image = DynamicImage::ImageRgb8(image);
        if vertical {
            image
        } else {
            image.rotate90()
        }
    }
    #[test]
    fn splits_vertical_and_horizontal_sheets_preserving_background() {
        for vertical in [true, false] {
            let image = sheet(vertical);
            let views = views(&image);
            assert_eq!(views.len(), 2);
            assert_eq!(views[0].to_rgb8().get_pixel(0, 0), &Rgb([170, 170, 170]));
            assert!(views.iter().all(|v| if vertical {
                v.height() == 400
            } else {
                v.width() == 400
            }));
        }
    }
    #[test]
    fn splits_a_grid_but_never_emits_more_than_four_panels() {
        let mut image = RgbImage::from_pixel(600, 400, Rgb([170, 170, 170]));
        for col in 0..3 {
            for row in 0..2 {
                for y in row * 200 + 40..row * 200 + 160 {
                    for x in col * 200 + 40..col * 200 + 160 {
                        image.put_pixel(x, y, Rgb([220, 20, 40]));
                    }
                }
            }
        }
        let panels = views(&DynamicImage::ImageRgb8(image));
        assert!(panels.len() >= 2 && panels.len() <= 4);
    }

    #[test]
    fn refuses_single_design_blank_busy_border_and_small_dimension_labels() {
        assert!(views(&DynamicImage::new_rgb8(400, 400)).is_empty());
        let mut image = RgbImage::from_pixel(400, 400, Rgb([170, 170, 170]));
        for y in 100..350 {
            for x in 80..320 {
                image.put_pixel(x, y, Rgb([20, 40, 80]));
            }
        }
        // A detached dimension label above the product must not become a second design.
        for y in 20..30 {
            for x in 100..300 {
                image.put_pixel(x, y, Rgb([10, 20, 30]));
            }
        }
        assert!(views(&DynamicImage::ImageRgb8(image)).is_empty());
        let busy = DynamicImage::ImageRgb8(RgbImage::from_fn(400, 400, |x, y| {
            if (x + y) % 2 == 0 {
                Rgb([0, 0, 0])
            } else {
                Rgb([255, 255, 255])
            }
        }));
        assert!(views(&busy).is_empty());
    }
}

/// Disconnected substantial objects in a product-only view on white. Unlike sheet gutters, this
/// supports two identical items whose branches nearly touch. Each output contains only its own ink.
pub(super) fn objects(image: &DynamicImage) -> Vec<DynamicImage> {
    let rgb = on_white(&image.thumbnail(MAX_SIDE, MAX_SIDE));
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    if w < 64 || h < 64 {
        return Vec::new();
    }
    let ink: Vec<_> = rgb.pixels().map(|p| p.0.iter().any(|&c| c < 237)).collect();
    // At the bounded analysis size two near-touching items can share one antialiased pixel.
    // Find components on eroded ink, then restore each component's own one-pixel fringe.
    let core: Vec<bool> = (0..ink.len())
        .map(|at| {
            let (x, y) = (at % w, at / w);
            x > 0
                && y > 0
                && x + 1 < w
                && y + 1 < h
                && (y - 1..=y + 1).all(|yy| (x - 1..=x + 1).all(|xx| ink[yy * w + xx]))
        })
        .collect();
    let mut visited = vec![false; ink.len()];
    let mut objects = Vec::new();
    for start in 0..ink.len() {
        if !core[start] || visited[start] {
            continue;
        }
        visited[start] = true;
        let mut stack = vec![start];
        let mut pixels = Vec::new();
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        while let Some(at) = stack.pop() {
            let (x, y) = (at % w, at / w);
            pixels.push(at);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let next = yy * w + xx;
                    if core[next] && !visited[next] {
                        visited[next] = true;
                        stack.push(next);
                    }
                }
            }
        }
        if pixels.len() < w * h / 100 || x1 - x0 + 1 < w / 10 || y1 - y0 + 1 < h / 5 {
            continue;
        }
        objects.push((x0, y0, x1, y1, pixels));
        if objects.len() > MAX_PANELS {
            return Vec::new();
        }
    }
    if objects.len() < 2 {
        return Vec::new();
    }
    let original = on_white(image);
    let (sx, sy) = (
        original.width() as f32 / w as f32,
        original.height() as f32 / h as f32,
    );
    objects
        .into_iter()
        .map(|(x0, y0, x1, y1, pixels)| {
            let mut own = vec![false; w * h];
            for at in pixels {
                let (x, y) = (at % w, at / w);
                for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        if ink[yy * w + xx] {
                            own[yy * w + xx] = true;
                        }
                    }
                }
            }
            let (x0, y0, x1, y1) = (
                x0.saturating_sub(1),
                y0.saturating_sub(1),
                (x1 + 1).min(w - 1),
                (y1 + 1).min(h - 1),
            );
            let (left, top) = (
                (x0 as f32 * sx).floor() as u32,
                (y0 as f32 * sy).floor() as u32,
            );
            let (right, bottom) = (
                (((x1 + 1) as f32 * sx).ceil() as u32).min(original.width()),
                (((y1 + 1) as f32 * sy).ceil() as u32).min(original.height()),
            );
            let pad = 8;
            let view =
                image::RgbImage::from_fn(right - left + 2 * pad, bottom - top + 2 * pad, |x, y| {
                    if x < pad || y < pad || x >= right - left + pad || y >= bottom - top + pad {
                        return image::Rgb([255, 255, 255]);
                    }
                    let (xx, yy) = (left + x - pad, top + y - pad);
                    let at = ((yy as f32 / sy) as usize).min(h - 1) * w
                        + ((xx as f32 / sx) as usize).min(w - 1);
                    if own[at] {
                        *original.get_pixel(xx, yy)
                    } else {
                        image::Rgb([255, 255, 255])
                    }
                });
            DynamicImage::ImageRgb8(view)
        })
        .collect()
}

#[cfg(test)]
mod object_tests {
    use super::*;
    use image::Rgb;
    #[test]
    fn splits_near_touching_objects_without_copying_the_neighbor() {
        let mut image = image::RgbImage::from_pixel(400, 300, Rgb([255, 255, 255]));
        for y in 30..270 {
            for x in 40..170 {
                image.put_pixel(x, y, Rgb([100, 30, 20]));
            }
            for x in 230..360 {
                image.put_pixel(x, y, Rgb([20, 30, 100]));
            }
        }
        // A thin antialiased bridge must not merge the two substantial objects.
        for x in 170..230 {
            image.put_pixel(x, 150, Rgb([180, 180, 180]));
        }
        let parts = objects(&DynamicImage::ImageRgb8(image));
        assert_eq!(parts.len(), 2);
        for part in parts {
            let rgb = part.to_rgb8();
            let red = rgb.pixels().any(|p| p.0 == [100, 30, 20]);
            let blue = rgb.pixels().any(|p| p.0 == [20, 30, 100]);
            assert_ne!(red, blue);
        }
        assert!(
            objects(&DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                400,
                300,
                Rgb([255, 255, 255])
            )))
            .is_empty()
        );
    }
}
