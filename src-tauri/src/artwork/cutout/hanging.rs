//! Detect a separate wall bracket above a substantial suspended face. Never infer identity from
//! mounting hardware. All segmentation operates at a bounded resolution; no learned model needed.
use image::{Rgb, RgbImage};

pub(super) enum Focus {
    Absent,
    /// A bracket was found but no face below it. Dimension lines and the bases of bookends look
    /// like one, so only detected hardware is cleared to the border background; other pixels remain.
    Hardware(RgbImage),
    Face {
        image: RgbImage,
        bounds: [u32; 4],
    },
}
struct Part {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    pixels: Vec<usize>,
}
impl Part {
    fn w(&self) -> usize {
        self.x1 - self.x0 + 1
    }
    fn h(&self) -> usize {
        self.y1 - self.y0 + 1
    }
    fn area(&self) -> usize {
        self.w() * self.h()
    }
}
fn neighbours(at: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (at % w, at / w);
    (y.saturating_sub(1)..=(y + 1).min(h - 1))
        .flat_map(move |yy| (x.saturating_sub(1)..=(x + 1).min(w - 1)).map(move |xx| yy * w + xx))
}
fn bracket(p: &Part, labels: &[usize], id: usize, w: usize, h: usize) -> bool {
    // Mounting arms are sparse; broad filled product panels must remain intact.
    if p.w() < w / 4
        || p.h() < h / 10
        || p.pixels.len() < p.w() * 3
        || p.pixels.len() * 100 > p.area() * 40
    {
        return false;
    }
    if super::bracket_refs::matches(p.w(), p.h(), |x, y| labels[(p.y0 + y) * w + p.x0 + x] == id) {
        return true;
    }
    // A bracket needs a projecting arm near its top as well as a vertical mounting plate.
    // A product outline can have a straight side (e.g. a stained-glass animal's leg), but that
    // must never make the entire product disposable hardware.
    let top = p.y0 + p.h() / 3;
    let minimum_thickness = 3.max(p.h() * 3 / 100);
    // Follow a curved arm across columns; it need not form one straight horizontal row.
    let arm_columns = (p.x0..=p.x1)
        .filter(|&x| (p.y0..=top).filter(|&y| labels[y * w + x] == id).count() >= minimum_thickness)
        .count();
    if arm_columns * 100 < p.w() * 80 {
        return false;
    }
    // A mounting plate is a solid narrow vertical strip near either end of the projecting arm.
    // Dimension lines are too thin; a plain rectangular sign is too broad.
    let y0 = p.y0 + p.h() / 32;
    let y1 = p.y1 - p.h() / 32;
    let mut run = 0usize;
    let mut plates = 0usize;
    for x in p.x0..=p.x1 + 1 {
        let edge = x <= p.x1 && (x < p.x0 + p.w() / 4 || x > p.x1 - p.w() / 4);
        let solid = edge
            && (y0..=y1).filter(|&y| labels[y * w + x] == id).count() * 100 >= (y1 - y0 + 1) * 94;
        if solid {
            run += 1;
        } else {
            if run >= 3.max(p.w() * 3 / 100) && run <= p.w() / 5 {
                plates += 1;
            }
            run = 0;
        }
    }
    // Two full-height side rails belong to a frame, not a single wall mounting plate.
    plates == 1
}

pub(super) fn focus(picture: &RgbImage) -> Focus {
    // imageops::thumbnail uses the requested dimensions exactly; preserve the original aspect
    // before comparing the shape with workshop references or interpreting mounting geometry.
    let scale = (512.0 / picture.width().max(picture.height()).max(1) as f32).min(1.0);
    let width = (picture.width() as f32 * scale).round().max(1.0) as u32;
    let height = (picture.height() as f32 * scale).round().max(1.0) as u32;
    let small = image::imageops::thumbnail(picture, width, height);
    let (w, h) = (small.width() as usize, small.height() as usize);
    if w < 64 || h < 64 {
        return Focus::Absent;
    }
    let border: Vec<_> = small
        .enumerate_pixels()
        .filter(|(x, y, _)| *x == 0 || *y == 0 || *x as usize == w - 1 || *y as usize == h - 1)
        .map(|(_, _, p)| p.0)
        .collect();
    let background: [u8; 3] = std::array::from_fn(|c| {
        let mut v: Vec<_> = border.iter().map(|p| p[c]).collect();
        v.sort_unstable();
        v[v.len() / 2]
    });
    let delta = |p: [u8; 3]| {
        (0..3)
            .map(|c| p[c].abs_diff(background[c]))
            .max()
            .unwrap_or(0)
    };
    let flat = border.iter().filter(|&&p| delta(p) <= 6).count() * 4 >= border.len() * 3;
    let ink: Vec<bool> = small
        .pixels()
        .map(|p| {
            if flat {
                delta(p.0) > 6
            } else {
                *p.0.iter().max().unwrap() < 112
            }
        })
        .collect();
    // Opening disconnects thin chains while retaining the plate/arm and the sign's solid rim.
    let eroded: Vec<bool> = (0..ink.len())
        .map(|i| {
            let (x, y) = (i % w, i / w);
            x > 0 && y > 0 && x + 1 < w && y + 1 < h && neighbours(i, w, h).all(|j| ink[j])
        })
        .collect();
    let opened: Vec<bool> = (0..ink.len())
        .map(|i| neighbours(i, w, h).any(|j| eroded[j]))
        .collect();
    let mut labels = vec![0usize; ink.len()];
    let mut parts = Vec::new();
    let mut stack = Vec::new();
    for start in 0..ink.len() {
        if !opened[start] || labels[start] != 0 {
            continue;
        }
        let id = parts.len() + 1;
        labels[start] = id;
        stack.push(start);
        let mut p = Part {
            x0: w,
            y0: h,
            x1: 0,
            y1: 0,
            pixels: Vec::new(),
        };
        while let Some(at) = stack.pop() {
            p.x0 = p.x0.min(at % w);
            p.x1 = p.x1.max(at % w);
            p.y0 = p.y0.min(at / w);
            p.y1 = p.y1.max(at / w);
            p.pixels.push(at);
            for next in neighbours(at, w, h) {
                if opened[next] && labels[next] == 0 {
                    labels[next] = id;
                    stack.push(next);
                }
            }
        }
        parts.push(p);
    }
    let brackets: Vec<_> = parts
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            // Ignore dimension labels, but never classify a lower object as the top mounting arm.
            let product_above = parts.iter().any(|other| {
                other.y1 + h / 50 < p.y0
                    && other.area() * 16 >= w * h
                    && other.pixels.len() * 100 >= w * h
            });
            !product_above && bracket(p, &labels, i + 1, w, h)
        })
        .collect();
    if brackets.is_empty() {
        return Focus::Absent;
    }
    let body = parts
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            let aspect = p.w() as f32 / p.h() as f32;
            (0.45..=2.2).contains(&aspect)
                && p.area() * 16 >= w * h
                && p.pixels.len() * 100 >= w * h
                && brackets.iter().any(|(j, b)| {
                    i != j
                        && p.y0 > b.y0 + b.h() * 3 / 10
                        && p.y1 > b.y1 + p.h() / 5
                        && p.w() * 5 >= b.w() * 2
                        && p.h() * 2 >= b.h()
                        && p.x0 + p.w() / 2 >= b.x0.saturating_sub(b.w() / 5)
                        && p.x0 + p.w() / 2 <= b.x1 + b.w() / 5
                })
        })
        .max_by_key(|(_, p)| p.area());
    let Some((_, body)) = body else {
        let mut hardware = vec![false; ink.len()];
        for (_, part) in &brackets {
            for &at in &part.pixels {
                hardware[at] = true;
            }
        }
        // Opening shrinks thin edges. Cover the one-pixel fringe as well, without following
        // chains into another object or discarding a small product elsewhere in the image.
        let hardware: Vec<bool> = (0..ink.len())
            .map(|at| neighbours(at, w, h).any(|next| hardware[next]))
            .collect();
        let (sx, sy) = (
            picture.width() as f32 / w as f32,
            picture.height() as f32 / h as f32,
        );
        return Focus::Hardware(RgbImage::from_fn(
            picture.width(),
            picture.height(),
            |x, y| {
                let at = ((y as f32 / sy) as usize).min(h - 1) * w
                    + ((x as f32 / sx) as usize).min(w - 1);
                if hardware[at] {
                    // White paint on a gray sheet would leave a recognizable white bracket.
                    Rgb(background)
                } else {
                    *picture.get_pixel(x, y)
                }
            },
        ));
    };
    // Recover fine strokes from the original threshold, bounded to the body's box. The closed
    // face is seeded independently of the bracket, so chains cannot lead back into the arm.
    let mut mask = vec![false; ink.len()];
    stack.extend(body.pixels.iter().copied());
    while let Some(at) = stack.pop() {
        let (x, y) = (at % w, at / w);
        if mask[at] || !ink[at] || x < body.x0 || x > body.x1 || y < body.y0 || y > body.y1 {
            continue;
        }
        mask[at] = true;
        for next in neighbours(at, w, h) {
            if !mask[next] {
                stack.push(next);
            }
        }
    }
    let sx = picture.width() as f32 / w as f32;
    let sy = picture.height() as f32 / h as f32;
    let bounds = [
        (body.x0 as f32 * sx).floor() as u32,
        (body.y0 as f32 * sy).floor() as u32,
        ((body.x1 + 1) as f32 * sx)
            .ceil()
            .min(picture.width() as f32) as u32,
        ((body.y1 + 1) as f32 * sy)
            .ceil()
            .min(picture.height() as f32) as u32,
    ];
    let image = RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
        let xx = (x as f32 / sx) as usize;
        let yy = (y as f32 / sy) as usize;
        if mask[yy.min(h - 1) * w + xx.min(w - 1)] {
            *picture.get_pixel(x, y)
        } else {
            Rgb([255, 255, 255])
        }
    });
    Focus::Face { image, bounds }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn drawing(with_face: bool) -> RgbImage {
        RgbImage::from_fn(512, 640, |x, y| {
            let plate = (40..66).contains(&x) && (35..230).contains(&y);
            let arm = (60..430).contains(&x) && (40..65).contains(&y);
            let chain = (160..162).contains(&x) && (65..250).contains(&y);
            let face =
                with_face && (x as i32 - 285).pow(2) + (y as i32 - 420).pow(2) < 170_i32.pow(2);
            if plate || arm || chain {
                Rgb([0, 0, 0])
            } else if face {
                Rgb([30, 90, 180])
            } else {
                Rgb([220, 220, 220])
            }
        })
    }
    #[test]
    fn mounting_hardware_cannot_be_below_the_product() {
        assert!(matches!(
            focus(&image::imageops::rotate180(&drawing(true))),
            Focus::Absent
        ));
    }

    #[test]
    fn a_rectangular_product_panel_is_not_a_wall_bracket() {
        let image =
            crate::artwork::frames::decode(include_bytes!("../fixtures/florida-product-panel.jpg"))
                .unwrap();
        let mut views = vec![image.clone()];
        views.extend(super::super::photo_view(&image));
        for view in views {
            assert!(
                matches!(focus(&super::super::on_white(&view)), Focus::Absent),
                "keep product panels and their cutouts"
            );
        }
    }

    #[test]
    fn provided_hardware_only_images_are_removed_in_reversed_orientations() {
        for (reference, bytes) in [
            include_bytes!("../fixtures/bracket-curved-reference.png").as_slice(),
            include_bytes!("../fixtures/bracket-hooks-reference.png").as_slice(),
        ]
        .into_iter()
        .enumerate()
        {
            let image = crate::artwork::frames::decode(bytes).unwrap();
            let picture = super::super::on_white(&image);
            assert!(
                matches!(focus(&image::imageops::rotate180(&picture)), Focus::Absent),
                "do not accept an upside-down bracket"
            );
            for (orientation, picture) in
                [picture.clone(), image::imageops::flip_horizontal(&picture)]
                    .into_iter()
                    .enumerate()
            {
                let clean = match focus(&picture) {
                    Focus::Hardware(clean) => clean,
                    Focus::Face { bounds, .. } => panic!("reference {reference}, orientation {orientation}: unexpected face {bounds:?}"),
                    Focus::Absent => panic!("reference {reference}, orientation {orientation}: no hardware recognized"),
                };
                let dark_before = picture
                    .pixels()
                    .filter(|p| p.0.iter().all(|c| *c < 112))
                    .count();
                let dark_after = clean
                    .pixels()
                    .filter(|p| p.0.iter().all(|c| *c < 112))
                    .count();
                assert!(
                    dark_after * 4 < dark_before,
                    "remove the bracket, including in reverse orientation"
                );
            }
        }
    }

    #[test]
    fn curved_real_bracket_still_isolates_the_sign_face() {
        let image = crate::artwork::frames::decode(include_bytes!(
            "../fixtures/curved-hanging-bracket.jpg"
        ))
        .unwrap();
        for picture in [
            image.to_rgb8(),
            image::imageops::flip_horizontal(&image.to_rgb8()),
        ] {
            let Focus::Face { bounds, .. } = focus(&picture) else {
                panic!("curved arm must remain recognized")
            };
            assert!(bounds[1] > picture.height() / 3);
        }
    }

    #[test]
    fn stained_glass_cat_is_not_erased_as_mounting_hardware() {
        let image =
            crate::artwork::frames::decode(include_bytes!("../fixtures/stained-glass-cat.jpg"))
                .unwrap();
        for picture in [
            image.to_rgb8(),
            image::imageops::flip_horizontal(&image.to_rgb8()),
        ] {
            assert!(
                matches!(focus(&picture), Focus::Absent),
                "keep the complete product"
            );
        }
    }

    #[test]
    fn a_vertical_product_edge_without_a_projecting_arm_is_not_hardware() {
        let picture = RgbImage::from_fn(512, 640, |x, y| {
            let body = (x as i32 - 260).pow(2) + (y as i32 - 440).pow(2) * 2 < 140_i32.pow(2);
            let leg = (355..380).contains(&x) && (190..580).contains(&y);
            if body || leg {
                Rgb([0, 0, 0])
            } else {
                Rgb([94, 94, 94])
            }
        });
        for picture in [picture.clone(), image::imageops::flip_horizontal(&picture)] {
            assert!(matches!(focus(&picture), Focus::Absent));
        }
    }

    #[test]
    fn keeps_a_small_product_even_when_other_ink_is_below_three_percent() {
        let mut picture = drawing(false);
        // This object is too small/narrow to qualify as the suspended sign face.
        for y in 360..480 {
            for x in 270..300 {
                picture.put_pixel(x, y, Rgb([30, 90, 180]));
            }
        }
        for picture in [picture.clone(), image::imageops::flip_horizontal(&picture)] {
            let Focus::Hardware(clean) = focus(&picture) else {
                panic!("hardware not found")
            };
            let x = if picture.get_pixel(50, 80) == &Rgb([0, 0, 0]) {
                50
            } else {
                512 - 1 - 50
            };
            assert_eq!(*clean.get_pixel(x, 80), Rgb([220, 220, 220]));
            let x = if picture.get_pixel(285, 420) == &Rgb([30, 90, 180]) {
                285
            } else {
                512 - 1 - 285
            };
            assert_eq!(*clean.get_pixel(x, 420), Rgb([30, 90, 180]));
        }
    }

    #[test]
    fn drops_the_bracket_on_either_side_and_does_not_keep_hardware_only() {
        for picture in [
            drawing(true),
            image::imageops::flip_horizontal(&drawing(true)),
        ] {
            let Focus::Face { image, bounds } = focus(&picture) else {
                panic!("face not isolated");
            };
            assert!(bounds[1] > 230);
            let face = image::imageops::crop_imm(
                &image,
                bounds[0],
                bounds[1],
                bounds[2] - bounds[0],
                bounds[3] - bounds[1],
            )
            .to_image();
            assert!(
                matches!(focus(&face), Focus::Absent),
                "a plain face must not be mistaken for mounting hardware"
            );
            assert_eq!(*image.get_pixel(50, 80), Rgb([255, 255, 255]));
            assert_eq!(*image.get_pixel(512 - 50, 80), Rgb([255, 255, 255]));
            assert_ne!(*image.get_pixel(285, 420), Rgb([255, 255, 255]));
        }
        // Hardware alone is not a face: restore the background, leaving no bracket silhouette.
        let Focus::Hardware(clean) = focus(&drawing(false)) else {
            panic!("hardware not noticed");
        };
        assert_eq!(*clean.get_pixel(50, 80), Rgb([220, 220, 220]));
        assert_eq!(*clean.get_pixel(200, 50), Rgb([220, 220, 220]));
        assert_eq!(*clean.get_pixel(500, 600), Rgb([220, 220, 220]));
        assert!(matches!(focus(&clean), Focus::Absent));
        assert!(matches!(
            focus(&RgbImage::from_pixel(512, 640, Rgb([220, 220, 220]))),
            Focus::Absent
        ));
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires HANGING_TASK; read-only actual artwork/photo/video regression"]
async fn same_bracket_different_faces_are_not_geometric_matches() {
    use crate::artwork::{
        cutout, frames,
        local_features::{self, Extractor},
    };
    let root = std::path::PathBuf::from(std::env::var("HANGING_TASK").unwrap());
    let samples: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("samples.json")).unwrap()).unwrap();
    let art =
        frames::decode(&std::fs::read(samples["artwork"].as_str().unwrap()).unwrap()).unwrap();
    let drawings = cutout::artwork_views(art.clone());
    assert_eq!(
        drawings.len(),
        1,
        "a detected bracket must not leave an unmasked original fallback"
    );
    assert!(drawings[0].height() < art.height());
    let model = Extractor::new().unwrap();
    let a: Vec<_> = drawings
        .iter()
        .map(|im| model.extract(im).unwrap())
        .collect();
    assert!(local_features::compare(&a[0], &a[0]).unwrap().verified());
    let mut result = Vec::new();
    for media in samples["media"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["id"] != "33a0f1ff-d2d3-4dc4-83a2-5b0f39675413")
    {
        let pictures = frames::media_images(
            std::path::Path::new(media["path"].as_str().unwrap()),
            media["mime"].as_str().unwrap(),
        )
        .await
        .unwrap();
        let mut max = 0;
        for picture in pictures {
            let mut views = vec![picture.clone()];
            if let Some(face) = cutout::photo_view(&picture) {
                views.push(face);
            }
            for view in views {
                let b = model.extract(&view).unwrap();
                let e = local_features::compare(&a[0], &b).unwrap();
                max = max.max(e.inliers);
                assert!(!e.verified(), "different hanging faces: {e:?}");
                assert!(
                    local_features::compare(&b, &b).unwrap().verified(),
                    "face detail must remain usable"
                );
            }
        }
        println!("{}: max inliers={max}", media["id"]);
        result.push(serde_json::json!({"id":media["id"],"old":media["old"],"new_max_inliers":max,"verified":false}));
    }
    std::fs::write(
        root.join("regression.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
}
