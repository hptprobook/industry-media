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
