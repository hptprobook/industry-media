//! Shape references supplied by the workshop. Alpha defines hardware, not the PNG's RGB backdrop.
//! Compare complete connected candidates; a shared straight edge alone cannot erase a product.
use image::DynamicImage;
use std::sync::OnceLock;

const SIDE: usize = 64;
const REFERENCES: [&[u8]; 2] = [
    include_bytes!("../fixtures/bracket-curved-reference.png"),
    include_bytes!("../fixtures/bracket-hooks-reference.png"),
];

struct Template {
    aspect: f32,
    mask: Vec<bool>,
}

fn template(image: DynamicImage) -> Option<Template> {
    let rgba = image.to_rgba8();
    let (mut left, mut top, mut right, mut bottom) = (rgba.width(), rgba.height(), 0, 0);
    for (x, y, _) in rgba.enumerate_pixels().filter(|(_, _, p)| p[3] >= 128) {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
    }
    if right <= left || bottom <= top {
        return None;
    }
    let (width, height) = ((right - left) as usize, (bottom - top) as usize);
    Some(Template {
        aspect: width as f32 / height as f32,
        mask: sample(width, height, |x, y| {
            rgba.get_pixel(left + x as u32, top + y as u32)[3] >= 128
        }),
    })
}

fn sample(width: usize, height: usize, pixel: impl Fn(usize, usize) -> bool) -> Vec<bool> {
    (0..SIDE * SIDE)
        .map(|at| {
            let x = ((at % SIDE) * 2 + 1) * width / (SIDE * 2);
            let y = ((at / SIDE) * 2 + 1) * height / (SIDE * 2);
            pixel(x.min(width - 1), y.min(height - 1))
        })
        .collect()
}

fn agrees(candidate: &[bool], reference: &[bool]) -> bool {
    // Workshop brackets stay upright; horizontal reversal covers the opposite wall side.
    [(false, false), (true, false)]
        .iter()
        .any(|&(flip_x, flip_y)| {
            let (mut intersection, mut union) = (0usize, 0usize);
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let xx = if flip_x { SIDE - 1 - x } else { x };
                    let yy = if flip_y { SIDE - 1 - y } else { y };
                    let (a, b) = (candidate[y * SIDE + x], reference[yy * SIDE + xx]);
                    intersection += usize::from(a && b);
                    union += usize::from(a || b);
                }
            }
            union > 0 && intersection * 100 >= union * 60
        })
}

pub(super) fn matches(width: usize, height: usize, pixel: impl Fn(usize, usize) -> bool) -> bool {
    static TEMPLATES: OnceLock<Vec<Template>> = OnceLock::new();
    if width == 0 || height == 0 {
        return false;
    }
    let templates = TEMPLATES.get_or_init(|| {
        REFERENCES
            .iter()
            .filter_map(|bytes| image::load_from_memory(bytes).ok().and_then(template))
            .collect()
    });
    let aspect = width as f32 / height as f32;
    let candidate = sample(width, height, pixel);
    templates.iter().any(|reference| {
        (0.8..=1.25).contains(&(aspect / reference.aspect)) && agrees(&candidate, &reference.mask)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplied_references_match_both_sides_but_not_a_solid_panel() {
        for bytes in REFERENCES {
            let template = template(image::load_from_memory(bytes).unwrap()).unwrap();
            for (flip_x, flip_y) in [(false, false), (true, false)] {
                let mask: Vec<_> = (0..SIDE * SIDE)
                    .map(|at| {
                        let x = at % SIDE;
                        let y = at / SIDE;
                        let xx = if flip_x { SIDE - 1 - x } else { x };
                        let yy = if flip_y { SIDE - 1 - y } else { y };
                        template.mask[yy * SIDE + xx]
                    })
                    .collect();
                assert!(agrees(&mask, &template.mask));
            }
            assert!(!agrees(&vec![true; SIDE * SIDE], &template.mask));
            let upside_down: Vec<_> = template.mask.iter().rev().copied().collect();
            assert!(
                !agrees(&upside_down, &template.mask),
                "only left/right reversal is allowed"
            );
        }
    }
}
