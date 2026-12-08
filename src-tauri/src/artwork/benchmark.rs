//! Opt-in, read-only XFeat-only benchmark on local image paths.
use super::local_features::{compare, Extractor};
#[test]
#[ignore = "requires SAMPLE_LIST and BENCH_REPORT; local images only"]
fn benchmark_local_matching() {
    let paths: Vec<String> =
        serde_json::from_slice(&std::fs::read(std::env::var("SAMPLE_LIST").unwrap()).unwrap())
            .unwrap();
    let model = Extractor::new().unwrap();
    let mut samples = Vec::new();
    let mut features = Vec::new();
    for path in paths {
        let image = image::open(&path).unwrap();
        let start = std::time::Instant::now();
        let found = model.extract(&image).unwrap();
        samples.push(serde_json::json!({"image":path,"xfeat_ms":start.elapsed().as_millis(),"points":found.points.len()}));
        features.push(found);
    }
    let mut pairs = Vec::new();
    for (i, a) in features.iter().enumerate() {
        for (j, b) in features.iter().enumerate().skip(i) {
            let start = std::time::Instant::now();
            let e = compare(a, b);
            if i == j {
                assert!(e.verified());
            }
            pairs.push(serde_json::json!({"a":i,"b":j,"inliers":e.inliers,"verified":e.verified(),"matching_ms":start.elapsed().as_millis()}));
        }
    }
    std::fs::write(
        std::env::var("BENCH_REPORT").unwrap(),
        serde_json::to_vec_pretty(&serde_json::json!({"samples":samples,"pairs":pairs})).unwrap(),
    )
    .unwrap();
}
