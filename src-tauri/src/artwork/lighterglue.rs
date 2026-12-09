//! XFeat's learned six-layer matcher, embedded ONNX/CPU. Raw matches are proposals;
//! local_features also requires independent descriptor geometry and correspondence consensus.
//! An inference error must reach the scan barrier; it is never converted to a negative match.
use super::local_features::Features;
use rten::{Model, ValueView};
use std::sync::{Mutex, OnceLock};

const CONFIDENCE: f32 = 0.1;
static MATCHER: OnceLock<Result<Mutex<Model>, String>> = OnceLock::new();

pub(super) fn match_indices(a: &Features, b: &Features) -> Result<Vec<(usize, usize)>, String> {
    if !a.valid() || !b.valid() {
        return Err("LIGHTERGLUE_INVALID_FEATURES".into());
    }
    let (n, m) = (a.points.len(), b.points.len());
    if n < 4 || m < 4 {
        return Ok(Vec::new());
    }
    let model = MATCHER
        .get_or_init(|| {
            Model::load_static_slice(include_bytes!("../../resources/lighterglue/model.onnx"))
                .map(Mutex::new)
                .map_err(|e| format!("LIGHTERGLUE_LOAD: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)?;
    // Bound concurrent CPU/memory use when several scan commands are waiting.
    let model = model.lock().map_err(|_| "LIGHTERGLUE_LOCK".to_string())?;
    let normalize = |f: &Features| {
        let [w, h] = f.image_size.map(|s| s as f32);
        let scale = w.max(h) / 2.0;
        f.points
            .iter()
            .flat_map(|p| [(p[0] * w - w / 2.0) / scale, (p[1] * h - h / 2.0) / scale])
            .collect::<Vec<_>>()
    };
    let k0 = normalize(a);
    let k1 = normalize(b);
    let d0: Vec<f32> = a.descriptors.iter().flatten().copied().collect();
    let d1: Vec<f32> = b.descriptors.iter().flatten().copied().collect();
    let run = || -> Result<Vec<(usize, usize)>, Box<dyn std::error::Error>> {
        let values = [
            ("keypoints0", ValueView::from_shape([1, n, 2], &k0)?),
            ("keypoints1", ValueView::from_shape([1, m, 2], &k1)?),
            ("descriptors0", ValueView::from_shape([1, n, 64], &d0)?),
            ("descriptors1", ValueView::from_shape([1, m, 64], &d1)?),
        ];
        let mut inputs = Vec::new();
        for (name, value) in values {
            inputs.push((model.node_id(name)?, value.into()));
        }
        let [output] = model.run_n(inputs, [model.node_id("scores")?], None)?;
        let (shape, scores) = output.into_shape_vec::<f32, 3>()?;
        if shape != [1, n, m] {
            return Err("LIGHTERGLUE_SHAPE".into());
        }
        filter(&scores, n, m).map_err(Into::into)
    };
    run().map_err(|e| format!("LIGHTERGLUE_RUN: {e}"))
}

/// Same mutual-best and strict confidence gate as upstream filter_matches. Ties keep the first.
fn filter(scores: &[f32], n: usize, m: usize) -> Result<Vec<(usize, usize)>, &'static str> {
    if n == 0
        || m == 0
        || scores.len() != n * m
        || scores.iter().any(|v| !v.is_finite() || *v > 0.001)
    {
        return Err("LIGHTERGLUE_SCORES");
    }
    let mut rows = vec![0; n];
    let mut cols = vec![0; m];
    for i in 0..n {
        for j in 0..m {
            if scores[i * m + j] > scores[i * m + rows[i]] {
                rows[i] = j;
            }
            if scores[i * m + j] > scores[cols[j] * m + j] {
                cols[j] = i;
            }
        }
    }
    Ok(rows
        .into_iter()
        .enumerate()
        .filter(|&(i, j)| cols[j] == i && scores[i * m + j].exp() > CONFIDENCE)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_enforces_mutual_confidence_and_stable_ties() {
        assert_eq!(
            filter(&[-0.2, -3.0, -0.3, -0.4], 2, 2).unwrap(),
            vec![(0, 0)]
        );
        assert_eq!(filter(&[-0.2; 4], 2, 2).unwrap(), vec![(0, 0)]);
        assert!(filter(&[-3.0; 4], 2, 2).unwrap().is_empty());
        assert!(filter(&[f32::NAN], 1, 1).is_err());
        assert!(filter(&[1.0], 1, 1).is_err());
        assert!(filter(&[-1.0], 1, 2).is_err());
    }
}

#[cfg(test)]
#[test]
fn embedded_matcher_matches_upstream_real_image_correspondences() {
    // Exact XFeat outputs from the octopus artwork/photo and one unrelated package photo.
    // Expected correspondences come from the official weights through Kornia, pruning disabled.
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/lighterglue.json")).unwrap();
    for pair in fixture["pairs"].as_array().unwrap() {
        let a: Features =
            serde_json::from_value(fixture["features"][pair["a"].as_str().unwrap()].clone())
                .unwrap();
        let b: Features =
            serde_json::from_value(fixture["features"][pair["b"].as_str().unwrap()].clone())
                .unwrap();
        let indices = match_indices(&a, &b).unwrap();
        let expected: Vec<(usize, usize)> =
            serde_json::from_value(pair["matches"].clone()).unwrap();
        assert_eq!(indices, expected);
        assert_eq!(
            super::local_features::compare(&a, &b).unwrap().verified(),
            pair["b"] == "octopus-0"
        );
        let mut small_a = a.clone();
        small_a.points.truncate(4);
        small_a.descriptors.truncate(4);
        let mut small_b = b.clone();
        small_b.points.truncate(7);
        small_b.descriptors.truncate(7);
        assert!(match_indices(&small_a, &small_b).is_ok());
        small_a.image_size = [0, 0];
        assert!(match_indices(&small_a, &small_b).is_err());
    }
}
