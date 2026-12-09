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
            let e = compare(a, b).unwrap();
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

/// Export exactly the shipped extractor's normalized features, not a reimplementation in Python.
#[tokio::test]
#[ignore = "requires LG_TASK_DIR and LG_SAMPLE_DIR; read-only local LighterGlue benchmark"]
async fn export_lighterglue_features() {
    use super::{cutout, frames};
    let root = std::path::PathBuf::from(std::env::var("LG_SAMPLE_DIR").unwrap());
    let task = std::path::PathBuf::from(std::env::var("LG_TASK_DIR").unwrap());
    let model = Extractor::new().unwrap();
    let art = frames::decode(&std::fs::read(root.join("2142-898-max.png")).unwrap()).unwrap();
    let mut samples = Vec::new();
    for (i, image) in cutout::artwork_views(art).into_iter().enumerate() {
        let start = std::time::Instant::now();
        let features = model.extract(&image).unwrap();
        samples.push(serde_json::json!({"id":format!("art-{i}"),"kind":"artwork","label":"octopus","width":image.width(),"height":image.height(),"features":features,"extract_ms":start.elapsed().as_secs_f64()*1000.0}));
    }
    for (file, label) in [
        ("2026-12-09 09.37.35.jpg", "octopus"),
        ("2026-12-09 08.43.09.jpg", "negative-1"),
        ("2026-12-09 08.44.07.jpg", "negative-2"),
        ("2026-12-09 08.44.14.jpg", "negative-3"),
        ("2026-12-09 08.44.18.jpg", "negative-4"),
    ] {
        let image = frames::decode(&std::fs::read(root.join(file)).unwrap()).unwrap();
        let mut views = vec![image.clone()];
        if let Some(view) = cutout::photo_view(&image) {
            views.push(view);
        }
        for (i, image) in views.into_iter().enumerate() {
            let start = std::time::Instant::now();
            let features = model.extract(&image).unwrap();
            samples.push(serde_json::json!({"id":format!("{label}-{i}"),"kind":"photo","label":label,"width":image.width(),"height":image.height(),"features":features,"extract_ms":start.elapsed().as_secs_f64()*1000.0}));
        }
        println!("exported {file}");
    }
    let mut pairs = Vec::new();
    for a in samples.iter().filter(|s| s["kind"] == "artwork") {
        let fa: super::local_features::Features =
            serde_json::from_value(a["features"].clone()).unwrap();
        for b in samples.iter().filter(|s| s["kind"] == "photo") {
            let fb = serde_json::from_value(b["features"].clone()).unwrap();
            let start = std::time::Instant::now();
            let evidence = compare(&fa, &fb).unwrap();
            pairs.push(serde_json::json!({"a":a["id"],"b":b["id"],"evidence":evidence,"verified":evidence.verified(),"native_dev_ms":start.elapsed().as_secs_f64()*1000.0}));
        }
    }
    std::fs::write(task.join("features.json"),serde_json::to_vec(&serde_json::json!({"version":super::local_features::VERSION,"samples":samples,"native_baseline":pairs})).unwrap()).unwrap();
}
