//! XFeat local descriptors on a portable Rust ONNX runtime. Geometric evidence only reranks
//! a bounded shortlist; it never confirms an order or replaces OCR/cosine filtering.

use image::{imageops::FilterType, DynamicImage};
use imageproc::geometric_transformations::Projection;
use rten::{Model, ValueView};
use serde::{Deserialize, Serialize};

pub const VERSION: &str = "xfeat-only-v2-512px-192pts-top3-ransac1";
pub const SHORTLIST: usize = 20;
const POINTS: usize = 192;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Features {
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
        self.points.len() == self.descriptors.len()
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
}

/// Mutual nearest neighbours with an ambiguity check reject repeated motifs before RANSAC.
pub fn compare(a: &Features, b: &Features) -> Evidence {
    if !a.valid() || !b.valid() || a.descriptors.len() < 4 || b.descriptors.len() < 4 {
        return Evidence::default();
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
    let pairs: Vec<_> = forward
        .into_iter()
        .filter(|&(i, j)| reverse[j].0 == i)
        .map(|(i, j)| (a.points[i], b.points[j]))
        .collect();
    geometric(&pairs)
}

/// Bound video geometry work: shortlist the three most similar view pairs from XFeat's own
/// summaries, then verify their local correspondences. All decoded frames remain searchable.
pub fn compare_views(a: &[Features], b: &[Features]) -> Evidence {
    let summaries_a: Vec<_> = a.iter().map(Features::summary).collect();
    let summaries_b: Vec<_> = b.iter().map(Features::summary).collect();
    let mut pairs: Vec<_> = summaries_a
        .iter()
        .enumerate()
        .flat_map(|(i, x)| {
            summaries_b
                .iter()
                .enumerate()
                .map(move |(j, y)| (i, j, x.iter().zip(y).map(|(x, y)| x * y).sum::<f32>()))
        })
        .collect();
    pairs.sort_by(|a, b| b.2.total_cmp(&a.2));
    pairs
        .into_iter()
        .take(3)
        .map(|(i, j, _)| compare(&a[i], &b[j]))
        .max_by_key(|e| (e.verified(), e.inliers))
        .unwrap_or_default()
}

fn geometric(pairs: &[([f32; 2], [f32; 2])]) -> Evidence {
    let mut result = Evidence {
        matches: pairs.len(),
        ..Evidence::default()
    };
    if pairs.len() < 4 {
        return result;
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
            let bounds = |axis, target| {
                let coordinate =
                    |p: &([f32; 2], [f32; 2])| if target { p.1[axis] } else { p.0[axis] };
                let min = kept.iter().map(coordinate).fold(f32::INFINITY, f32::min);
                let max = kept
                    .iter()
                    .map(coordinate)
                    .fold(f32::NEG_INFINITY, f32::max);
                max - min
            };
            result.inliers = kept.len();
            result.coverage =
                (bounds(0, false) * bounds(1, false)).min(bounds(0, true) * bounds(1, true));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn summary_is_normalized_and_empty_images_have_no_direction() {
        let empty = Features {
            points: Vec::new(),
            descriptors: Vec::new(),
        };
        assert!(empty.summary().iter().all(|v| *v == 0.0));
        let f = Features {
            points: vec![[0.5, 0.5]],
            descriptors: vec![vec![0.125; 64]],
        };
        let norm = f.summary().iter().map(|v| v * v).sum::<f32>();
        assert!((norm - 1.0).abs() < 1e-5);
    }
    #[test]
    fn corrupt_or_ambiguous_descriptors_do_not_produce_evidence() {
        let invalid = Features {
            points: vec![[0.5, 0.5]; 8],
            descriptors: vec![vec![1.0]; 8],
        };
        assert!(!compare(&invalid, &invalid).verified());
        let repeated = Features {
            points: vec![[0.5, 0.5]; 20],
            descriptors: vec![vec![0.125; 64]; 20],
        };
        assert_eq!(compare(&repeated, &repeated).matches, 0);
    }
    #[test]
    fn geometry_accepts_a_spread_transform_and_rejects_tiny_evidence() {
        let pairs: Vec<_> = (0..25)
            .map(|i| {
                let p = [(i % 5) as f32 / 5.0 + 0.05, (i / 5) as f32 / 5.0 + 0.05];
                (p, [p[0] * 0.7 + 0.1, p[1] * 0.8 + 0.05])
            })
            .collect();
        assert!(geometric(&pairs).verified());
        assert!(!geometric(&pairs[..4]).verified());
        let clustered: Vec<_> = pairs
            .iter()
            .map(|(a, b)| ([a[0] * 0.01, a[1] * 0.01], [b[0] * 0.01, b[1] * 0.01]))
            .collect();
        assert!(!geometric(&clustered).verified());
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
        assert!(compare(&features, &features).verified());
    }
}
