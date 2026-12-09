//! Read-only comparison of saved real misses against the current extractor.
#[tokio::test]
#[ignore = "requires TEXTLESS_MISS_TASK; real local geometry, no remote writes"]
async fn inspect_saved_textless_misses() {
    use super::{
        cutout, frames,
        local_features::{self, Extractor},
    };
    let root = std::path::PathBuf::from(std::env::var("TEXTLESS_MISS_TASK").unwrap());
    let samples: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("geometry-samples.json")).unwrap())
            .unwrap();
    let model = std::sync::Arc::new(Extractor::new().unwrap());
    let mut artworks = Vec::new();
    for art in samples["artwork"].as_array().unwrap() {
        let image = frames::decode(&std::fs::read(art["path"].as_str().unwrap()).unwrap()).unwrap();
        let features = cutout::artwork_views(image)
            .iter()
            .map(|i| model.extract(i).unwrap())
            .collect::<Vec<_>>();
        artworks.push((
            art["sha"].as_str().unwrap().to_string(),
            art["path"].as_str().unwrap().to_string(),
            features,
        ));
    }
    let mut rows = Vec::new();
    for media in samples["media"].as_array().unwrap() {
        let images = frames::media_images(
            std::path::Path::new(media["path"].as_str().unwrap()),
            media["mime"].as_str().unwrap(),
        )
        .await
        .unwrap();
        let features = cutout::media_view_records(images)
            .into_iter()
            .map(|(image, parent)| {
                let mut feature = model.extract(&image).unwrap();
                feature.component_of = parent;
                feature
            })
            .collect::<Vec<_>>();
        let mut scores = Vec::new();
        println!("MEDIA {} VIEWS {}", media["id"], features.len());
        for (sha, art_path, art) in &artworks {
            if media
                .get("expected")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s != sha)
            {
                continue;
            }
            let mut e = local_features::compare_views(art, &features).unwrap();
            if !e.verified() {
                if let Some(closer) = super::detail_cache::closer_look(
                    model.clone(),
                    std::sync::Arc::new(art.clone()),
                    std::sync::Arc::new(features.clone()),
                    std::path::Path::new(art_path),
                    std::path::Path::new(media["path"].as_str().unwrap()),
                    media["mime"].as_str().unwrap(),
                )
                .await
                .unwrap()
                {
                    e = closer;
                }
            }
            scores.push(serde_json::json!({"sha":sha,"inliers":e.inliers,"matches":e.matches,"coverage":e.coverage,"verified":e.verified()}));
        }
        scores.sort_by_key(|e| std::cmp::Reverse(e["inliers"].as_u64().unwrap()));
        println!(
            "MEDIA {} TOP {:?}",
            media["id"],
            &scores[..scores.len().min(2)]
        );
        rows.push(serde_json::json!({"media":media["id"],"scores":scores}));
    }
    std::fs::write(
        root.join("geometry-results.json"),
        serde_json::to_vec_pretty(&rows).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
#[ignore = "requires TEXTLESS_VIEW and TEXTLESS_MISS_TASK; local diagnostic views"]
async fn inspect_component_views() {
    let image =
        super::frames::decode(&std::fs::read(std::env::var("TEXTLESS_VIEW").unwrap()).unwrap())
            .unwrap();
    let dir = std::path::PathBuf::from(std::env::var("TEXTLESS_MISS_TASK").unwrap());
    for (i, (image, parent)) in super::cutout::media_view_records(vec![image])
        .into_iter()
        .enumerate()
    {
        image
            .save(dir.join(format!("object-view-{i}.png")))
            .unwrap();
        println!("view {i} parent {parent:?}");
    }
}

#[tokio::test]
#[ignore = "requires SILVER_OCR_TASK; read-only OCR diagnostic"]
async fn inspect_silver_ocr() {
    use super::ocr::{SystemTextReader, TextReader};
    let root = std::path::PathBuf::from(std::env::var("SILVER_OCR_TASK").unwrap());
    let image =
        super::frames::decode(
            &std::fs::read(root.join(
                "artwork/1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a.jpg",
            ))
            .unwrap(),
        )
        .unwrap();
    if let Some(view) = super::cutout::design_view(&image) {
        println!(
            "ART DESIGN {:?}",
            SystemTextReader.read_artwork(vec![view]).await.unwrap()
        );
    }
    let image =
        super::frames::decode(&std::fs::read(root.join("media/4250.jpg")).unwrap()).unwrap();
    for (i, (image, parent)) in super::cutout::media_view_records(vec![image])
        .into_iter()
        .enumerate()
    {
        image
            .save(root.join(format!("silver-view-{i}.png")))
            .unwrap();
        println!(
            "PHOTO {i} {parent:?} {:?}",
            SystemTextReader.read(vec![image]).await.unwrap()
        );
    }
}

#[tokio::test]
#[ignore = "requires ALBUM_MISS_TASK; writes only a temporary snapshot copy"]
async fn saved_album_admission() {
    let root = std::path::PathBuf::from(std::env::var("ALBUM_MISS_TASK").unwrap());
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("snapshot.sqlite");
    std::fs::copy(root.join("snapshot.sqlite"), &path).unwrap();
    let db = crate::database::open(&path).await.unwrap();
    for sql in [
        "UPDATE artwork_embeddings SET model_version=? WHERE model_version LIKE '%v9%'",
        "UPDATE media_embeddings SET model_version=? WHERE model_version LIKE '%v9%'",
        "UPDATE artwork_pair_scores SET model_version=? WHERE model_version LIKE '%v9%'",
    ] {
        sqlx::query(sql)
            .bind(super::local_features::VERSION)
            .execute(&db)
            .await
            .unwrap();
    }
    let rows: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("geometry-results.json")).unwrap())
            .unwrap();
    for row in rows.as_array().unwrap() {
        for score in row["scores"].as_array().unwrap() {
            sqlx::query("INSERT OR REPLACE INTO artwork_pair_scores(artwork_sha,media_id,model_version,matches,inliers,coverage) VALUES(?,?,?,?,?,?)")
            .bind(score["sha"].as_str().unwrap()).bind(row["media"].as_str().unwrap())
            .bind(if row["media"].as_str().unwrap()=="22652bc3-3147-4223-a81d-3e60268364f3" || row["media"].as_str().unwrap()=="c1ccc7bc-409c-42af-ba30-0c91deb6106b" {super::local_features::VERSION.to_string()} else {super::detail_cache::photo_pair_version()}).bind(score["matches"].as_i64().unwrap())
            .bind(score["inliers"].as_i64().unwrap()).bind(score["coverage"].as_f64().unwrap())
            .execute(&db).await.unwrap();
        }
    }
    let matching = super::matching::Matching::load(&db).await.unwrap();
    let arrow = matching
        .orders
        .iter()
        .find(|o| o.order.pw_order_id.as_deref() == Some("4264659647"))
        .unwrap();
    let anchor = matching
        .orders
        .iter()
        .find(|o| o.order.pw_order_id.as_deref() == Some("4233607945-ITC"))
        .unwrap();
    for id in [
        "8d3fe790-4ef5-4bed-ac33-5ca3752fa73c",
        "c1ccc7bc-409c-42af-ba30-0c91deb6106b",
    ] {
        assert!(matching.ranked(arrow).iter().any(|r| r.media.info.id == id));
        assert!(matching.identity_verified(&arrow.order.sub_barcode, id));
    }
    for id in [
        "4e1fccf7-39a8-4034-9353-034dcfa839c4",
        "22652bc3-3147-4223-a81d-3e60268364f3",
    ] {
        assert!(!matching
            .ranked(anchor)
            .iter()
            .any(|r| r.media.info.id == id));
        assert!(matching
            .lettering_review(anchor)
            .iter()
            .any(|r| r.media.info.id == id));
        assert!(!matching.identity_verified(&anchor.order.sub_barcode, id));
    }
    if std::env::var_os("ANCHOR_RECOVER").is_some() {
        sqlx::query("DELETE FROM artwork_pair_scores WHERE artwork_sha <> '1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a' OR media_id NOT IN ('4e1fccf7-39a8-4034-9353-034dcfa839c4','22652bc3-3147-4223-a81d-3e60268364f3')").execute(&db).await.unwrap();
        let cache = temp.path().join("cache");
        std::fs::create_dir(&cache).unwrap();
        std::fs::copy(
            root.join(
                "artwork/1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a.jpg",
            ),
            cache.join("1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a-full.jpg"),
        )
        .unwrap();
        let media = temp.path().join("media");
        let paths:Vec<String>=sqlx::query_scalar("SELECT local_file_path FROM telegram_media WHERE id IN ('4e1fccf7-39a8-4034-9353-034dcfa839c4','22652bc3-3147-4223-a81d-3e60268364f3')").fetch_all(&db).await.unwrap();
        for path in paths {
            let target = media.join(&path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::copy(
                root.join("media")
                    .join(std::path::Path::new(&path).file_name().unwrap()),
                target,
            )
            .unwrap();
        }
        super::identity_recheck::index(&db, &cache, &media, &super::ocr::SystemTextReader)
            .await
            .unwrap();
        let decisions:Vec<(String,String)>=sqlx::query_as("SELECT media_id,words FROM artwork_identity_rechecks WHERE reader_version='rectified-single-design-v1'").fetch_all(&db).await.unwrap();
        println!("DECISIONS {decisions:?}");
        let recovered = super::matching::Matching::load(&db).await.unwrap();
        for id in [
            "4e1fccf7-39a8-4034-9353-034dcfa839c4",
            "22652bc3-3147-4223-a81d-3e60268364f3",
        ] {
            assert!(
                recovered.identity_verified("42000000019856", id),
                "missing identity {id}"
            );
            let order = recovered
                .orders
                .iter()
                .find(|o| o.order.sub_barcode == "42000000019856")
                .unwrap();
            assert!(recovered
                .ranked(order)
                .iter()
                .any(|r| r.media.info.id == id));
        }
    }
}

#[tokio::test]
#[ignore = "requires ANCHOR_OCR_TASK; local OCR diagnostic"]
async fn inspect_anchor_lines() {
    use super::ocr::{SystemTextReader, TextReader};
    let root = std::path::PathBuf::from(std::env::var("ANCHOR_OCR_TASK").unwrap());
    for name in [
        "artwork/1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a.jpg",
        "silver-view-2.png",
        "silver-view-3.png",
    ] {
        let image = super::frames::decode(&std::fs::read(root.join(name)).unwrap()).unwrap();
        let image = if name.starts_with("artwork/") {
            super::cutout::design_view(&image).unwrap()
        } else {
            image
        };
        println!(
            "BLOCKS {name} {:?}",
            super::ocr::read_blocks(image.clone()).await.unwrap()
        );
        for (top, bottom) in [
            (0.2, 0.7),
            (0.25, 0.65),
            (0.3, 0.7),
            (0.3, 0.6),
            (0.35, 0.65),
        ] {
            let y = (image.height() as f32 * top) as u32;
            let h = (image.height() as f32 * (bottom - top)) as u32;
            let band = image.crop_imm(0, y, image.width(), h);
            println!(
                "BAND {name} {top}-{bottom} {:?}",
                SystemTextReader.read_artwork(vec![band]).await.unwrap()
            );
        }
    }
}

#[tokio::test]
#[ignore = "requires ANCHOR_OCR_TASK; local rectification diagnostic"]
async fn inspect_rectified_anchor() {
    use super::ocr::{SystemTextReader, TextReader};
    let root = std::path::PathBuf::from(std::env::var("ANCHOR_OCR_TASK").unwrap());
    let art =
        super::frames::decode(
            &std::fs::read(root.join(
                "artwork/1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a.jpg",
            ))
            .unwrap(),
        )
        .unwrap();
    println!(
        "RAW BLOCKS {:?}",
        super::ocr::read_blocks(art.clone()).await.unwrap()
    );
    let art = super::cutout::design_view(&art).unwrap();
    let model = super::local_features::Extractor::new().unwrap();
    let a = model.extract(&art).unwrap();
    for name in ["silver-view-2.png", "silver-view-3.png"] {
        let image = super::frames::decode(&std::fs::read(root.join(name)).unwrap()).unwrap();
        let b = model.extract(&image).unwrap();
        println!(
            "EVIDENCE {name} {:?}",
            super::local_features::compare(&a, &b).unwrap()
        );
        if let Some(image) = super::local_features::rectify_for_ocr(&art, &image, &a, &b).unwrap() {
            image.save(root.join(format!("rectified-{name}"))).unwrap();
            println!(
                "RECTIFIED {name} {:?}",
                SystemTextReader
                    .read_artwork(vec![image.clone()])
                    .await
                    .unwrap()
            );
            for (top, bottom) in [(0.2, 0.8), (0.25, 0.75), (0.3, 0.7)] {
                let y = (image.height() as f32 * top) as u32;
                let h = (image.height() as f32 * (bottom - top)) as u32;
                println!(
                    "RECT BAND {name} {top}-{bottom} {:?}",
                    SystemTextReader
                        .read_artwork(vec![image.crop_imm(0, y, image.width(), h)])
                        .await
                        .unwrap()
                );
            }
        }
    }
}

#[tokio::test]
#[ignore = "requires ANCHOR_OCR_TASK; read-only frame OCR"]
async fn inspect_anchor_frame_text() {
    use super::ocr::{SystemTextReader, TextReader};
    let root = std::path::PathBuf::from(std::env::var("ANCHOR_OCR_TASK").unwrap());
    let images = super::frames::media_images(&root.join("media/4249.mp4"), "video/mp4")
        .await
        .unwrap();
    for (i, image) in images.into_iter().enumerate() {
        println!(
            "FRAME {i} {:?}",
            super::ocr::read_blocks(image.clone()).await.unwrap()
        );
        println!(
            "TEXT {i} {:?}",
            SystemTextReader.read_artwork(vec![image]).await.unwrap()
        );
    }
}

#[tokio::test]
#[ignore = "requires REFRESH_LOCAL_IDENTITY_DATA/CACHE; app must be closed, derived local cache only"]
async fn refresh_local_identity_cache() {
    let data = std::path::PathBuf::from(std::env::var("REFRESH_LOCAL_IDENTITY_DATA").unwrap());
    let cache = std::path::PathBuf::from(std::env::var("REFRESH_LOCAL_IDENTITY_CACHE").unwrap());
    let config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(data.join("config.json")).unwrap()).unwrap();
    assert_eq!(config["autoUploadEnabled"], false);
    let db = crate::database::open(&data.join("db/app.sqlite"))
        .await
        .unwrap();
    let active: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE state IN ('running','pending')")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(active, 0);
    let with_third = std::env::var_os("REFRESH_ANCHOR_THIRD").is_some();
    if with_third {
        super::detail_cache::index_media(
            &db,
            &cache,
            &data.join("media/original"),
            "df0d0527-8c7e-48db-807d-32afcc0f1680",
        )
        .await
        .unwrap();
        let scores:Vec<(String,i64)>=sqlx::query_as("SELECT media_id,inliers FROM artwork_pair_scores WHERE artwork_sha='1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a' AND model_version LIKE '%photo-tone128%'").fetch_all(&db).await.unwrap();
        println!("PHOTO POLICY SCORES {scores:?}");
    }
    // Production OCR/indexing only: this has no Industry/Telegram client or assignment call.
    super::identity_recheck::index(
        &db,
        &cache,
        &data.join("media/original"),
        &super::ocr::SystemTextReader,
    )
    .await
    .unwrap();
    let matching = super::matching::Matching::load(&db).await.unwrap();
    let order = matching
        .orders
        .iter()
        .find(|o| o.order.pw_order_id.as_deref() == Some("4233607945-ITC"))
        .unwrap();
    let mut ids = vec![
        "4e1fccf7-39a8-4034-9353-034dcfa839c4",
        "22652bc3-3147-4223-a81d-3e60268364f3",
    ];
    if with_third {
        ids.push("df0d0527-8c7e-48db-807d-32afcc0f1680");
    }
    for id in ids {
        if id == "df0d0527-8c7e-48db-807d-32afcc0f1680" {
            assert!(matching
                .display_candidates(order)
                .iter()
                .any(|(r, review)| r.media.info.id == id && *review));
            assert!(!matching.ranked(order).iter().any(|r| r.media.info.id == id));
            assert!(!matching.identity_verified(&order.order.sub_barcode, id));
        } else {
            assert!(matching.identity_verified(&order.order.sub_barcode, id));
            assert!(matching.ranked(order).iter().any(|r| r.media.info.id == id));
        }
    }
    let mut retained = 0;
    for media in &matching.media {
        if let Some(code) = &media.info.confirmed_sub_barcode {
            let owner = matching
                .orders
                .iter()
                .find(|o| &o.order.sub_barcode == code)
                .expect("assigned order missing from Media");
            assert!(matching
                .display_candidates(owner)
                .iter()
                .any(|(r, _)| r.media.info.id == media.info.id));
            retained += 1;
        }
    }
    println!("Retained selected media visible: {retained}");
    println!("Anchor: two exact matches preserved; third geometry-only file visible for manual review when requested");
}

#[tokio::test]
#[ignore = "requires ANCHOR_OCR_TASK; local remaining-photo geometry diagnostic"]
async fn inspect_anchor_third_photo() {
    let root = std::path::PathBuf::from(std::env::var("ANCHOR_OCR_TASK").unwrap());
    let art =
        super::frames::decode(
            &std::fs::read(root.join(
                "artwork/1204f73c62346af4b8859fc877a731dfd81a0b199f4503ccc7570e973ed3705a.jpg",
            ))
            .unwrap(),
        )
        .unwrap();
    let art = super::cutout::design_view(&art).unwrap();
    let model = super::local_features::Extractor::new().unwrap();
    let a = model.extract(&art).unwrap();
    let photo =
        super::frames::decode(&std::fs::read(root.join("media/4251.jpg")).unwrap()).unwrap();
    for (i, (view, parent)) in super::cutout::media_view_records(vec![photo])
        .into_iter()
        .enumerate()
    {
        if parent.is_none() {
            continue;
        }
        if let Some((clean, bounds)) = super::cutout::matching_subject(&view) {
            println!("COMPONENT {i} SUBJECT MASK {bounds:?}");
            clean
                .save(root.join(format!("third-extractor-{i}.png")))
                .unwrap();
        } else {
            println!("COMPONENT {i} NO SUBJECT MASK");
        }
        let rgb = view.to_rgb8();
        for threshold in [0, 96, 128, 160, 192, 224] {
            let candidate = if threshold == 0 {
                view.clone()
            } else {
                image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(
                    view.width(),
                    view.height(),
                    |x, y| {
                        let v = if rgb.get_pixel(x, y).0.iter().any(|&c| c < threshold) {
                            0
                        } else {
                            255
                        };
                        image::Rgb([v, v, v])
                    },
                ))
            };
            let b = model.extract(&candidate).unwrap();
            let e = super::local_features::compare(&a, &b).unwrap();
            println!("COMPONENT {i} THRESHOLD {threshold}: {e:?}");
        }
    }
}
