//! XFeat descriptors on portable Rust/ONNX. Geometry accepts only correspondences shared by
//! independent descriptor matching and LighterGlue, with actual spatial support in both images.

use image::{imageops::FilterType, DynamicImage};
use imageproc::geometric_transformations::Projection;
use rten::{Model, ValueView};
use serde::{Deserialize, Serialize};

pub const VERSION: &str =
    "xfeat-lg-v12-upright-bracket-refs-512px-192pts-fixed6-conf01-consensus-hull1";
pub const SHORTLIST: usize = 20;
const POINTS: usize = 192;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Features {
    pub image_size: [u32; 2],
    /// Index of a complete product view containing this component. Components only prove a media
    /// match when every sibling independently verifies against the same artwork view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_of: Option<usize>,
    pub points: Vec<[f32; 2]>,
    pub descriptors: Vec<Vec<f32>>,
}

impl Features {
    /// Cheap shortlist descriptor only. This is never used as proof of an order match.
    pub fn summary(&self) -> Vec<f32> {
        let mut vector = vec![0.0; 64];
        for descriptor in &self.descriptors {
            for (sum, value) in vector.iter_mut().zip(descriptor) {
                *sum += value;
            }
        }
        let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 1e-8 {
            vector.iter_mut().for_each(|v| *v /= norm);
        }
        vector
    }
    pub fn valid(&self) -> bool {
        self.image_size.iter().all(|s| *s > 0)
            && self.points.len() == self.descriptors.len()
            && self.points.len() <= POINTS
            && self
                .points
                .iter()
                .all(|p| p.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)))
            && self
                .descriptors
                .iter()
                .all(|d| d.len() == 64 && d.iter().all(|v| v.is_finite()))
    }
}

pub struct Extractor(Model);

impl Extractor {
    pub fn new() -> Result<Self, String> {
        Model::load_static_slice(include_bytes!("../../resources/xfeat/model.onnx"))
            .map(Self)
            .map_err(|e| format!("XFEAT_LOAD: {e}"))
    }

    pub fn extract(&self, image: &DynamicImage) -> Result<Features, String> {
        if image.width() == 0 || image.height() == 0 {
            return Err("XFEAT_EMPTY".into());
        }
        let subject = super::cutout::matching_subject(image).map(|(picture, _)| picture);
        let image = subject.as_ref().unwrap_or(image);
        let scale = (512.0 / image.width().max(image.height()) as f32).min(1.0);
        // The bundled TopK is 192. A minimum 128x128 grid gives at least 256 descriptors.
        let w = (((image.width() as f32 * scale) as u32 / 32) * 32).max(128);
        let h = (((image.height() as f32 * scale) as u32 / 32) * 32).max(128);
        let rgb = image.resize_exact(w, h, FilterType::Triangle).to_rgb8();
        let area = (w * h) as usize;
        let mut pixels = vec![0.0f32; area * 3];
        for (i, p) in rgb.pixels().enumerate() {
            for c in 0..3 {
                pixels[c * area + i] = f32::from(p[c]) / 255.0;
            }
        }
        let run = || -> Result<Features, Box<dyn std::error::Error>> {
            let input = ValueView::from_shape([1, 3, h as usize, w as usize], &pixels)?;
            let outputs = [self.0.node_id("keypoints")?, self.0.node_id("descriptors")?];
            let [p, d] = self.0.run_n(
                vec![(self.0.node_id("images")?, input.into())],
                outputs,
                None,
            )?;
            let (ps, p) = p.into_shape_vec::<f32, 2>()?;
            let (ds, d) = d.into_shape_vec::<f32, 2>()?;
            if ps[1] != 2 || ds[1] != 64 || ps[0] != ds[0] {
                return Err("XFEAT_SHAPE".into());
            }
            let mut features = Features {
                image_size: [image.width(), image.height()],
                component_of: None,
                points: Vec::new(),
                descriptors: Vec::new(),
            };
            for i in 0..ps[0].min(POINTS) {
                let point = [p[i * 2] / w as f32, p[i * 2 + 1] / h as f32];
                let mut descriptor = d[i * 64..(i + 1) * 64].to_vec();
                let norm = descriptor.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm < 1e-8 || !norm.is_finite() || !point.iter().all(|x| x.is_finite()) {
                    continue;
                }
                descriptor.iter_mut().for_each(|x| *x /= norm);
                features.points.push(point);
                features.descriptors.push(descriptor);
            }
            Ok(features)
        };
        run().map_err(|e| format!("XFEAT_RUN: {e}"))
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Evidence {
    pub matches: usize,
    pub inliers: usize,
    pub coverage: f32,
}

impl Evidence {
    pub fn verified(self) -> bool {
        self.inliers >= 12
            && self.inliers as f32 / self.matches.max(1) as f32 >= 0.35
            && self.coverage >= 0.08
    }

    /// Nearly all matches agree but they cover too little: typically a product that is small in the
    /// photo. Worth a closer look; never a match by itself.
    pub fn promising(self) -> bool {
        !self.verified() && self.inliers >= 12 && self.inliers as f32 >= 0.6 * self.matches as f32
    }

    /// The rule for a second look. Cropping both pictures makes coverage easy to reach, so far more
    /// points have to agree.
    pub fn confirmed_closer(self) -> bool {
        self.verified() && self.inliers >= 24 && self.inliers as f32 >= 0.6 * self.matches as f32
    }
}

/// Left, top, right, bottom of the agreeing points in the second picture, as fractions of it.
pub type Region = [f32; 4];

/// Learned mutual correspondences are still subject to the unchanged geometry gates.
pub fn compare(a: &Features, b: &Features) -> Result<Evidence, String> {
    Ok(locate(a, b)?.0)
}

fn locate(a: &Features, b: &Features) -> Result<(Evidence, Region, Region), String> {
    if !a.valid() || !b.valid() {
        return Err("LIGHTERGLUE_INVALID_FEATURES".into());
    }
    let independent = descriptor_matches(a, b);
    let raw: Vec<_> = independent
        .iter()
        .map(|&(i, j)| (a.points[i], b.points[j]))
        .collect();
    let raw_geometry = geometric_regions(&raw).0;
    if !raw_geometry.verified() && !raw_geometry.promising() {
        return Ok(Default::default());
    }
    // Learned confidence alone overmatches repeated lettering and generic contour fragments.
    // Admit only correspondences independently supported by descriptor distance and ambiguity.
    let pairs: Vec<_> = super::lighterglue::match_indices(a, b)?
        .into_iter()
        .filter(|pair| independent.contains(pair))
        .map(|(i, j)| (a.points[i], b.points[j]))
        .collect();
    Ok(geometric_regions(&pairs))
}

fn descriptor_matches(a: &Features, b: &Features) -> Vec<(usize, usize)> {
    if a.points.len() < 4 || b.points.len() < 4 {
        return Vec::new();
    }
    let mut forward = Vec::new();
    let mut reverse = vec![(0usize, f32::NEG_INFINITY); b.descriptors.len()];
    for (i, da) in a.descriptors.iter().enumerate() {
        let (mut best, mut second, mut at) = (f32::NEG_INFINITY, f32::NEG_INFINITY, 0);
        for (j, db) in b.descriptors.iter().enumerate() {
            let score: f32 = da.iter().zip(db).map(|(x, y)| x * y).sum();
            if score > best {
                second = best;
                best = score;
                at = j;
            } else if score > second {
                second = score;
            }
            if score > reverse[j].1 {
                reverse[j] = (i, score);
            }
        }
        if best >= 0.78 && (1.0 - best) < 0.8 * (1.0 - second) {
            forward.push((i, at));
        }
    }
    forward
        .into_iter()
        .filter(|&(i, j)| reverse[j].0 == i)
        .collect()
}

/// Each artwork view keeps its own budget of three photo/video frames. Extra sheet panels must
/// never push a previously verified original/cutout pair out of a global top-three shortlist.
pub fn compare_views(a: &[Features], b: &[Features]) -> Result<Evidence, String> {
    compare_views_with(a, b, compare)
}

fn compare_views_with(
    a: &[Features],
    b: &[Features],
    mut compare: impl FnMut(&Features, &Features) -> Result<Evidence, String>,
) -> Result<Evidence, String> {
    let summaries_b: Vec<_> = b.iter().map(Features::summary).collect();
    let mut best = Evidence::default();
    for artwork in a {
        let summary = artwork.summary();
        let mut frames: Vec<_> = summaries_b
            .iter()
            .enumerate()
            .map(|(j, frame)| {
                (
                    j,
                    summary.iter().zip(frame).map(|(x, y)| x * y).sum::<f32>(),
                )
            })
            .collect();
        frames.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (j, _) in frames
            .into_iter()
            .filter(|(j, _)| b[*j].component_of.is_none())
            .take(3)
        {
            let evidence = compare(artwork, &b[j])?;
            if (evidence.verified(), evidence.inliers) > (best.verified(), best.inliers) {
                best = evidence;
            }
        }
        // Never admit a single fragment of a mixed group photo. All components from the same
        // complete view must agree with this artwork; use the weakest component's evidence.
        let parents: std::collections::HashSet<_> =
            b.iter().filter_map(|f| f.component_of).collect();
        for parent in parents {
            if parent >= b.len() || b[parent].component_of.is_some() {
                continue;
            }
            let parts: Vec<_> = b
                .iter()
                .filter(|f| f.component_of == Some(parent))
                .collect();
            if parts.len() < 2 {
                continue;
            }
            let mut weakest: Option<Evidence> = None;
            let mut all = true;
            for part in parts {
                let evidence = compare(artwork, part)?;
                if !evidence.verified() {
                    all = false;
                    break;
                }
                if weakest.is_none_or(|e| evidence.inliers < e.inliers) {
                    weakest = Some(evidence);
                }
            }
            if all {
                if let Some(e) = weakest {
                    if (e.verified(), e.inliers) > (best.verified(), best.inliers) {
                        best = e;
                    }
                }
            }
        }
    }
    Ok(best)
}

#[cfg(test)]
fn geometric(pairs: &[([f32; 2], [f32; 2])]) -> (Evidence, Region) {
    let (e, _, region) = geometric_regions(pairs);
    (e, region)
}

fn geometric_regions(pairs: &[([f32; 2], [f32; 2])]) -> (Evidence, Region, Region) {
    let (e, a, b, _) = geometric_alignment(pairs);
    (e, a, b)
}
fn geometric_alignment(
    pairs: &[([f32; 2], [f32; 2])],
) -> (Evidence, Region, Region, Option<Projection>) {
    let mut result = Evidence {
        matches: pairs.len(),
        ..Evidence::default()
    };
    let mut alignment = None;
    let mut region = Region::default();
    let mut artwork_region = Region::default();
    if pairs.len() < 4 {
        return (result, artwork_region, region, alignment);
    }
    let mut seed = 0x1abc1234_u64;
    for _ in 0..128 {
        let mut picked = Vec::with_capacity(4);
        while picked.len() < 4 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let index = (seed as usize) % pairs.len();
            if !picked.contains(&index) {
                picked.push(index);
            }
        }
        let from = std::array::from_fn(|i| {
            let p = pairs[picked[i]].0;
            (p[0], p[1])
        });
        let to = std::array::from_fn(|i| {
            let p = pairs[picked[i]].1;
            (p[0], p[1])
        });
        let Some(projection) = Projection::from_control_points(from, to) else {
            continue;
        };
        let inverse = projection.invert();
        let mut kept = Vec::new();
        for &(a, b) in pairs {
            let projected = projection * (a[0], a[1]);
            let back = inverse * (b[0], b[1]);
            if (projected.0 - b[0]).hypot(projected.1 - b[1]) < 0.015
                && (back.0 - a[0]).hypot(back.1 - a[1]) < 0.015
            {
                kept.push((a, b));
            }
        }
        if kept.len() > result.inliers {
            alignment = Some(projection);
            result.inliers = kept.len();
            // A bounding rectangle counts empty space between distant clusters as evidence.
            // Measure the actual convex support in BOTH images instead.
            result.coverage =
                support_area(kept.iter().map(|p| p.0)).min(support_area(kept.iter().map(|p| p.1)));
            artwork_region = kept.iter().fold([1.0, 1.0, 0.0, 0.0], |r: Region, (a, _)| {
                [
                    r[0].min(a[0]),
                    r[1].min(a[1]),
                    r[2].max(a[0]),
                    r[3].max(a[1]),
                ]
            });
            region = kept.iter().fold([1.0, 1.0, 0.0, 0.0], |r: Region, (_, b)| {
                [
                    r[0].min(b[0]),
                    r[1].min(b[1]),
                    r[2].max(b[0]),
                    r[3].max(b[1]),
                ]
            });
        }
    }
    (result, artwork_region, region, alignment)
}

/// Area of the convex hull in normalized image coordinates. Collinear points have zero area.
fn support_area(points: impl Iterator<Item = [f32; 2]>) -> f32 {
    let mut points: Vec<_> = points.collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return 0.0;
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| {
        (a[0] - o[0]) as f64 * (b[1] - o[1]) as f64 - (a[1] - o[1]) as f64 * (b[0] - o[0]) as f64
    };
    let mut hull = Vec::with_capacity(points.len() * 2);
    for &p in &points {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    let lower = hull.len();
    for &p in points.iter().rev().skip(1) {
        while hull.len() > lower && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    (hull
        .windows(2)
        .map(|p| p[0][0] as f64 * p[1][1] as f64 - p[0][1] as f64 * p[1][0] as f64)
        .sum::<f64>()
        .abs()
        * 0.5) as f32
}

/// Where to look again: the promising pair with the most agreeing points.
pub struct Target {
    pub frame: usize,
    pub artwork_region: Region,
    pub frame_region: Region,
}

pub fn zoom_target(artwork: &[Features], frames: &[Features]) -> Result<Option<Target>, String> {
    let mut best = None;
    let mut inliers = 0;
    for a in artwork {
        for (frame, b) in frames
            .iter()
            .enumerate()
            .filter(|(_, b)| b.component_of.is_none())
        {
            let (evidence, artwork_region, frame_region) = locate(a, b)?;
            if evidence.promising() && evidence.inliers > inliers {
                inliers = evidence.inliers;
                best = Some(Target {
                    frame,
                    artwork_region,
                    frame_region,
                });
            }
        }
    }
    Ok(best)
}

/// The part of a picture around `region`, with a margin of a quarter of its size on each side.
pub fn zoom(frame: &DynamicImage, region: Region) -> Option<DynamicImage> {
    let [left, top, right, bottom] = region;
    let (x, y) = ((right - left) * 0.25, (bottom - top) * 0.25);
    let pixel = |v: f32, size: u32| (v.clamp(0.0, 1.0) * size as f32) as u32;
    let (x0, y0) = (
        pixel(left - x, frame.width()),
        pixel(top - y, frame.height()),
    );
    let width = pixel(right + x, frame.width()).saturating_sub(x0);
    let height = pixel(bottom + y, frame.height()).saturating_sub(y0);
    (width >= 64 && height >= 64).then(|| frame.crop_imm(x0, y0, width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_components_must_match_the_same_reference_and_the_weakest_score_wins() {
        let f = |id: f32, parent| Features {
            image_size: [512, 512],
            component_of: parent,
            points: vec![[id, 0.0]],
            descriptors: vec![vec![0.125; 64]],
        };
        let art = vec![f(9.0, None)];
        let frames = vec![f(0.0, None), f(1.0, Some(0)), f(2.0, Some(0))];
        let score = |_: &Features, b: &Features| {
            Ok(if b.points[0][0] > 0.0 {
                Evidence {
                    matches: 30,
                    inliers: if b.points[0][0] == 1.0 { 25 } else { 17 },
                    coverage: 0.2,
                }
            } else {
                Evidence::default()
            })
        };
        assert_eq!(
            compare_views_with(&art, &frames, score).unwrap().inliers,
            17
        );
        let mixed = compare_views_with(&art, &frames, |a, b| {
            if b.points[0][0] == 2.0 {
                Ok(Evidence::default())
            } else {
                score(a, b)
            }
        })
        .unwrap();
        assert!(!mixed.verified());
        let single = vec![f(0.0, None), f(1.0, Some(0))];
        assert!(!compare_views_with(&art, &single, score).unwrap().verified());
    }

    #[test]
    fn summary_is_normalized_and_empty_images_have_no_direction() {
        let empty = Features {
            image_size: [512, 512],
            component_of: None,
            points: Vec::new(),
            descriptors: Vec::new(),
        };
        assert!(empty.summary().iter().all(|v| *v == 0.0));
        let f = Features {
            image_size: [512, 512],
            component_of: None,
            points: vec![[0.5, 0.5]],
            descriptors: vec![vec![0.125; 64]],
        };
        let norm = f.summary().iter().map(|v| v * v).sum::<f32>();
        assert!((norm - 1.0).abs() < 1e-5);
    }
    #[test]
    fn corrupt_or_ambiguous_descriptors_do_not_produce_evidence() {
        let invalid = Features {
            image_size: [512, 512],
            component_of: None,
            points: vec![[0.5, 0.5]; 8],
            descriptors: vec![vec![1.0]; 8],
        };
        assert!(compare(&invalid, &invalid).is_err());
        let repeated = Features {
            image_size: [512, 512],
            component_of: None,
            points: vec![[0.5, 0.5]; 20],
            descriptors: vec![vec![0.125; 64]; 20],
        };
        assert_eq!(compare(&repeated, &repeated).unwrap().matches, 0);
    }
    #[test]
    fn geometry_accepts_a_spread_transform_and_rejects_tiny_evidence() {
        let pairs: Vec<_> = (0..25)
            .map(|i| {
                let p = [(i % 5) as f32 / 5.0 + 0.05, (i / 5) as f32 / 5.0 + 0.05];
                (p, [p[0] * 0.7 + 0.1, p[1] * 0.8 + 0.05])
            })
            .collect();
        assert!(geometric(&pairs).0.verified());
        assert!(!geometric(&pairs[..4]).0.verified());
        let clustered: Vec<_> = pairs
            .iter()
            .map(|(a, b)| ([a[0] * 0.01, a[1] * 0.01], [b[0] * 0.01, b[1] * 0.01]))
            .collect();
        assert!(!geometric(&clustered).0.verified());
    }
    #[test]
    fn a_small_product_is_located_and_cropped_but_not_accepted() {
        let pairs: Vec<_> = (0..25)
            .map(|i| {
                let p = [(i % 5) as f32 / 5.0 + 0.05, (i / 5) as f32 / 5.0 + 0.05];
                (p, [p[0] * 0.2 + 0.4, p[1] * 0.2 + 0.6])
            })
            .collect();
        let (evidence, region) = geometric(&pairs);
        assert!(evidence.promising() && !evidence.verified());
        assert!((region[0] - 0.41).abs() < 0.001 && (region[3] - 0.77).abs() < 0.001);
        let frame = DynamicImage::ImageRgb8(image::RgbImage::new(1000, 1000));
        let crop = zoom(&frame, region).unwrap();
        assert!((238..=241).contains(&crop.width()));
        assert!(zoom(&frame, [0.5, 0.5, 0.51, 0.51]).is_none());
        let weak = Evidence {
            matches: 40,
            inliers: 15,
            coverage: 0.02,
        };
        assert!(!weak.promising());
    }
    #[test]
    fn extra_panel_cannot_displace_the_originals_geometry_budget() {
        let feature = Features {
            image_size: [512, 512],
            component_of: None,
            points: vec![[0.5, 0.5]],
            descriptors: vec![vec![0.125; 64]],
        };
        let mut count = 0;
        compare_views_with(
            &[feature.clone(), feature.clone()],
            &vec![feature.clone(); 4],
            |_, _| {
                count += 1;
                Ok(Evidence::default())
            },
        )
        .unwrap();
        assert_eq!(count, 6);
        assert!(
            compare_views_with(&[feature.clone()], &[feature], |_, _| Err(
                "inference failure".into()
            ))
            .is_err()
        );
    }

    #[test]
    fn distant_thin_clusters_do_not_turn_empty_space_into_coverage() {
        let points: Vec<_> = (0..20)
            .map(|i| {
                let x = 0.1 + (i as f32 / 20.0) * 0.7;
                [x, x + if i % 2 == 0 { 0.01 } else { -0.01 }]
            })
            .collect();
        let pairs: Vec<_> = points.iter().map(|&p| (p, p)).collect();
        let e = geometric(&pairs).0;
        assert_eq!(e.inliers, 20);
        assert!(e.coverage < 0.02);
        assert!(!e.verified());
        assert!(
            (support_area([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].into_iter()) - 1.0)
                .abs()
                < 1e-6
        );
        assert_eq!(
            support_area([[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]].into_iter()),
            0.0
        );
    }

    #[test]
    fn unrelated_engineer_whale_and_cyclist_doctor_have_insufficient_support() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/false-geometric-support.json")).unwrap();
        for case in fixture.as_array().unwrap() {
            let pairs: Vec<([f32; 2], [f32; 2])> =
                serde_json::from_value(case["pairs"].clone()).unwrap();
            let e = geometric(&pairs).0;
            assert!(e.inliers >= 12, "must exercise the former false positive");
            assert!(e.coverage < 0.08, "{e:?}");
            assert!(!e.verified());
        }
    }

    #[test]
    fn learned_matches_alone_cannot_admit_the_four_unrelated_video_pairs() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/unrelated-artwork-videos.json")).unwrap();
        for case in fixture.as_array().unwrap() {
            let a: Features = serde_json::from_value(case["a"].clone()).unwrap();
            let b: Features = serde_json::from_value(case["b"].clone()).unwrap();
            assert!(case["old"]["inliers"].as_u64().unwrap() >= 12);
            assert!(case["old"]["coverage"].as_f64().unwrap() >= 0.08);
            assert!(!compare(&a, &b).unwrap().verified());
        }
    }

    #[test]
    fn embedded_model_runs_on_cpu() {
        let image = DynamicImage::ImageRgb8(image::RgbImage::from_fn(192, 128, |x, y| {
            let v = ((x * 79 + y * 131 + (x * y) % 37) % 256) as u8;
            image::Rgb([v, v.wrapping_add(50), v.wrapping_add(100)])
        }));
        let extractor = Extractor::new().unwrap();
        let features = extractor.extract(&image).unwrap();
        assert!(!features.points.is_empty());
        assert!(compare(&features, &features).unwrap().verified());
    }
}

/// Score externally produced correspondences with the exact production geometry verifier.
#[cfg(test)]
#[test]
#[ignore = "requires LG_TASK_DIR with matcher-pairs.json from the local LighterGlue benchmark"]
fn evaluate_lighterglue_correspondences() {
    let root = std::path::PathBuf::from(std::env::var("LG_TASK_DIR").unwrap());
    let data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("matcher-pairs.json")).unwrap()).unwrap();
    let mut results = Vec::new();
    for entry in data.as_array().unwrap() {
        let pairs: Vec<([f32; 2], [f32; 2])> =
            serde_json::from_value(entry["points"].clone()).unwrap();
        let start = std::time::Instant::now();
        let evidence = geometric(&pairs).0;
        results.push(serde_json::json!({"a":entry["a"],"b":entry["b"],"matcher":entry["matcher"],"evidence":evidence,"verified":evidence.verified(),"geometry_dev_ms":start.elapsed().as_secs_f64()*1000.0}));
    }
    std::fs::write(
        root.join("geometry-results.json"),
        serde_json::to_vec_pretty(&results).unwrap(),
    )
    .unwrap();
    println!(
        "evaluated {} pairs with the unchanged Rust geometry verifier",
        results.len()
    );
}

pub(super) fn rectify_for_ocr(
    reference: &DynamicImage,
    frame: &DynamicImage,
    a: &Features,
    b: &Features,
) -> Result<Option<DynamicImage>, String> {
    let independent = descriptor_matches(a, b);
    let pairs: Vec<_> = super::lighterglue::match_indices(a, b)?
        .into_iter()
        .filter(|p| independent.contains(p))
        .map(|(i, j)| (a.points[i], b.points[j]))
        .collect();
    let (e, _, _, projection) = geometric_alignment(&pairs);
    #[cfg(test)]
    eprintln!("RECT ALIGNMENT {e:?}");
    // This projection locates text only. Admission still requires a separately verified complete
    // pair plus exact repeated OCR for every component; it never adds a geometry score.
    if e.inliers < 6 || (e.inliers as f32) < 0.65 * e.matches as f32 || e.coverage < 0.08 {
        return Ok(None);
    }
    let Some(projection) = projection else {
        return Ok(None);
    };
    let source = frame.to_rgb8();
    let mut out = image::RgbImage::new(reference.width(), reference.height());
    imageproc::geometric_transformations::warp_into_with(
        &source,
        |x, y| {
            let point = projection * (x / reference.width() as f32, y / reference.height() as f32);
            (
                point.0 * frame.width() as f32,
                point.1 * frame.height() as f32,
            )
        },
        imageproc::geometric_transformations::Interpolation::Bilinear,
        imageproc::geometric_transformations::Border::Constant(image::Rgb([255, 255, 255])),
        &mut out,
    );
    Ok(Some(DynamicImage::ImageRgb8(out)))
}
