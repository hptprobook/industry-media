use std::path::PathBuf;
use std::time::Instant;

use std::net::IpAddr;

use async_trait::async_trait;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

use super::fetch::{is_public, picture_url, FetchError, Fetcher};
use super::ocr::{OcrError, SystemTextReader, TextReader};
use super::service::FeatureError as EmbedError;
use super::service::{matched_first, rank_by_text, rank_media, Embedding};
use super::store::{self, NewOrder};
use super::sync::{
    index_media, index_pictures, media_thumb_path, order_of, read_media_text, request_sync,
};
use super::text_match::{self, Haystack};
use crate::jobs::Progress;

#[test]
fn share_links_become_picture_links() {
    let url = |raw: &str| picture_url(raw).unwrap().to_string();
    assert_eq!(
        url("https://files.example.com/s/AbC/download"),
        "https://files.example.com/s/AbC/preview"
    );
    assert_eq!(
        url("\"https://files.example.com/index.php/s/AbC\""),
        "https://files.example.com/index.php/s/AbC/preview"
    );
    assert_eq!(
        url("https://drive.google.com/file/d/xyz/view?usp=sharing"),
        "https://drive.google.com/thumbnail?id=xyz&sz=w1000"
    );
    assert_eq!(
        url("https://cdn.example.com/a/b.png"),
        "https://cdn.example.com/a/b.png"
    );
}

#[test]
fn local_and_insecure_addresses_are_refused() {
    for raw in [
        "http://example.com/a.png",
        "file:///etc/passwd",
        "https://u:p@example.com/a",
    ] {
        assert_eq!(picture_url(raw), Err(FetchError::InvalidUrl), "{raw}");
    }
    for raw in [
        "https://127.0.0.1/a",
        "https://10.1.2.3/a",
        "https://169.254.169.254/latest",
        "https://[::1]/a",
        "https://[::ffff:192.168.1.1]/a",
        "https://2130706433/a",
    ] {
        assert_eq!(picture_url(raw), Err(FetchError::BlockedHost), "{raw}");
    }
    let public = |ip: &str| is_public(ip.parse::<IpAddr>().unwrap());
    assert!(public("8.8.8.8") && public("2606:4700::1111"));
    assert!(!public("100.64.0.1") && !public("fd00::1") && !public("fe80::1"));
}

#[test]
fn queue_rows_yield_design_pictures_only() {
    let item = serde_json::from_value(serde_json::json!({
        "subBarcode": "SB-1",
        "mockup": "https://a/m.png",
        "design": [
            { "media": { "url": "https://a/file.cdr", "thumb_url": "https://a/t.png" } },
            { "media": { "url": "https://a/d.png", "thumb_url": "" } },
            { "media": {} },
            "junk"
        ]
    }))
    .unwrap();
    assert_eq!(
        order_of(item).refs,
        vec![
            ("design", "https://a/t.png".to_string()),
            ("design", "https://a/d.png".to_string()),
        ]
    );
    // Rows without these fields still parse.
    let bare = serde_json::from_value(serde_json::json!({ "subBarcode": "SB-2", "design": null }));
    assert!(order_of(bare.unwrap()).refs.is_empty());
}

fn png(colour: [u8; 3]) -> Vec<u8> {
    let mut bytes = Vec::new();
    RgbImage::from_pixel(8, 8, Rgb(colour))
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

/// `red`/`green` links answer with a picture, `text` with something else, others fail.
struct FakeFetcher(std::sync::Mutex<Vec<String>>);

#[async_trait]
impl Fetcher for FakeFetcher {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        self.0.lock().unwrap().push(url.to_string());
        match url {
            "red" => Ok(png([255, 0, 0])),
            "green" => Ok(png([0, 255, 0])),
            "text" => Ok(b"not a picture".to_vec()),
            _ => Err(FetchError::Http),
        }
    }
}

/// The mean colour stands in for the model.
struct ColourEmbedding;

#[async_trait]
impl Embedding for ColourEmbedding {
    async fn embed(&self, images: Vec<DynamicImage>) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(images
            .iter()
            .map(|i| {
                let p = i.to_rgb8().get_pixel(0, 0).0;
                p.iter().map(|&c| f32::from(c) / 255.0).collect()
            })
            .collect())
    }
}

/// The mean colour names the "text" of a picture.
struct ColourReader;

#[async_trait]
impl TextReader for ColourReader {
    async fn read(&self, images: Vec<DynamicImage>) -> Result<String, OcrError> {
        let red = images
            .iter()
            .all(|i| i.to_rgb8().get_pixel(0, 0).0[0] > 128);
        Ok(if red {
            "LISAMARIE"
        } else {
            "My Travel Memaries"
        }
        .into())
    }
}

fn order(code: &str, urls: &[&str]) -> NewOrder {
    NewOrder {
        sub_barcode: code.into(),
        pw_order_id: None,
        order_name: None,
        product_type: None,
        sku: None,
        refs: urls.iter().map(|u| ("design", u.to_string())).collect(),
    }
}

#[tokio::test]
async fn indexes_once_groups_shared_artwork_and_ranks() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    let orders = [
        order("A", &["green"]),
        order("B", &["red", "text"]),
        order("C", &["red", "gone"]),
        order("D", &[]),
    ];
    store::replace_orders(&db, &orders).await.unwrap();
    let fetcher = FakeFetcher(Default::default());
    let progress = Progress::default();
    let index = || async {
        index_pictures(
            &db,
            dir.path(),
            &fetcher,
            &ColourEmbedding,
            &ColourReader,
            &progress,
        )
        .await
        .map_err(|_| "index")
        .unwrap();
    };
    index().await;

    let counts = store::counts(&db).await.unwrap();
    assert_eq!(
        (
            counts.orders,
            counts.orders_without_artwork,
            counts.pictures_ready
        ),
        (4, 1, 2)
    );
    assert_eq!(
        (counts.pictures_failed, counts.pictures_unsupported),
        (1, 1)
    );

    // A second sync downloads only what failed.
    store::replace_orders(&db, &orders).await.unwrap();
    fetcher.0.lock().unwrap().clear();
    index().await;
    assert_eq!(*fetcher.0.lock().unwrap(), vec!["gone".to_string()]);

    // The text of an artwork is kept with it.
    let texts: Vec<String> = store::references(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.text)
        .collect();
    assert_eq!(texts, ["My Travel Memaries", "LISAMARIE"]);

    // An artwork shared by B and C is one reference.
    let shared: Vec<usize> = store::references(&db)
        .await
        .unwrap()
        .iter()
        .map(|r| r.orders.len())
        .collect();
    assert_eq!(shared, [1, 2]);

    // Orders that left the queue stop being candidates.
    store::replace_orders(&db, &orders[..1]).await.unwrap();
    assert_eq!(store::references(&db).await.unwrap().len(), 1);
}

#[tokio::test]
async fn downloaded_photos_are_ranked_per_order() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO telegram_chats (account_id, chat_id, kind, title)
         VALUES (1, 2, 'group', 'g')",
    )
    .execute(&db)
    .await
    .unwrap();
    for (n, name) in ["red", "green", "broken"].into_iter().enumerate() {
        let bytes = match name {
            "red" => png([255, 0, 0]),
            "green" => png([0, 255, 0]),
            _ => b"not a picture".to_vec(),
        };
        std::fs::write(dir.path().join(name), bytes).unwrap();
        sqlx::query(
            "INSERT INTO telegram_media (id, account_id, chat_id, message_id, message_date,
               media_type, mime_type, local_file_path, download_status)
             VALUES (?1, 1, 2, ?2, '2026-12-07T00:00:00Z', 'photo', 'image/png', ?1, 'completed')",
        )
        .bind(name)
        .bind(n as i64)
        .execute(&db)
        .await
        .unwrap();
    }
    read_media_text(
        &db,
        dir.path(),
        dir.path(),
        &ColourReader,
        &Progress::default(),
    )
    .await
    .map_err(|_| "read")
    .unwrap();
    assert_eq!(store::counts(&db).await.unwrap().media_read, 3);
    assert_eq!(store::unread_media(&db).await.unwrap().len(), 1);
    // Text alone is enough to be matched, before any vector exists.
    let name = [vec!["ISAMARIE".to_string()]];
    let by_name = |media: &[store::MediaVectors], code: &str| -> Vec<String> {
        let texts: Vec<Haystack> = media.iter().map(|m| Haystack::new(&m.text)).collect();
        rank_by_text(&name, &[], media, &texts, code)
            .iter()
            .map(|r| r.media.info.id.clone())
            .collect()
    };
    let unembedded = store::media_vectors(&db).await.unwrap();
    assert_eq!(by_name(&unembedded, "A"), ["red"]);
    assert!(rank_media(&[&[1.0, 0.0, 0.0]], &unembedded, "A").is_empty());

    let index = || async {
        index_media(
            &db,
            dir.path(),
            dir.path(),
            &ColourEmbedding,
            &Progress::default(),
        )
        .await
        .map_err(|_| "index")
        .unwrap();
    };
    index().await;
    assert!(media_thumb_path(dir.path(), "red").is_file());
    let counts = store::counts(&db).await.unwrap();
    assert_eq!(
        (counts.media_total, counts.media_ready, counts.media_failed),
        (3, 2, 1)
    );
    // Only the broken file is tried again.
    let again = store::unindexed_media(&db).await.unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].id, "broken");

    // Close to both test photos (0.75 and 0.66), so both pass the threshold.
    let reddish: &[f32] = &[0.75, 0.66, 0.0];
    let ids = |media: &[store::MediaVectors], code: &str| -> Vec<String> {
        rank_media(&[reddish], media, code)
            .iter()
            .map(|r| r.media.info.id.clone())
            .collect()
    };
    let media = store::media_vectors(&db).await.unwrap();
    assert_eq!(ids(&media, "A"), ["red", "green"]);
    assert!(rank_media(&[], &media, "A").is_empty());
    // Lettering no photo shows (often misread) falls back to appearance.
    let misread = [vec!["UZUINICAINI".to_string()]];
    let texts: Vec<Haystack> = media.iter().map(|m| Haystack::new(&m.text)).collect();
    let fallback = rank_by_text(&misread, &[reddish], &media, &texts, "A");
    assert_eq!(fallback.len(), 2);
    assert_eq!(fallback[0].media.info.id, "red");
    assert!(fallback.iter().all(|r| r.words.is_empty()));

    // Orders with something to look at come first, the others keep their order below.
    let page = |offset| matched_first(vec![1, 2, 3, 4, 5], |n| n % 2 == 1, 3, offset);
    assert_eq!(page(0), [2, 4, 1]);
    assert_eq!(page(3), [3, 5]);

    // Nothing at or below the threshold is offered.
    assert_eq!(rank_media(&[&[0.6, 0.0, 0.0]], &media, "A").len(), 2);

    // Confirming a whole list never takes a photo away from the order that has it.
    store::confirm(&db, "red", "B", 1, None).await.unwrap();
    let picks = [("red", 1, Some(0.75)), ("green", 2, Some(0.66))];
    store::confirm_all(&db, "A", &picks).await.unwrap();
    let after = store::media_vectors(&db).await.unwrap();
    assert_eq!(ids(&after, "A"), ["green"]);
    assert_eq!(ids(&after, "B"), ["red"]);
    store::unconfirm(&db, "green").await.unwrap();
    store::unconfirm(&db, "red").await.unwrap();

    // A photo given to one order is no longer offered to another, until taken back.
    store::confirm(&db, "red", "A", 1, Some(1.0)).await.unwrap();
    let media = store::media_vectors(&db).await.unwrap();
    assert_eq!(ids(&media, "A"), ["red", "green"]);
    assert_eq!(ids(&media, "B"), ["green"]);
    assert!(by_name(&media, "B").is_empty());
    // What the user confirmed stays listed even if its text does not match.
    store::confirm(&db, "green", "A", 2, None).await.unwrap();
    let confirmed = store::media_vectors(&db).await.unwrap();
    assert_eq!(by_name(&confirmed, "A"), ["red", "green"]);
    store::unconfirm(&db, "green").await.unwrap();
    store::unconfirm(&db, "red").await.unwrap();
    let media = store::media_vectors(&db).await.unwrap();
    assert_eq!(ids(&media, "B"), ["red", "green"]);
}

#[test]
fn reads_the_items_of_an_order_detail() {
    let detail = serde_json::json!({
        "pwOrderId": "4256497989",
        "status": "shipped",
        "children": [
            {"sku": "CLOCK", "productName": "Clock", "mockup": "https://x/mockup.jpg",
             "design": [{"media": {"url": "https://x/a.cdr", "thumb_url": "https://x/a.png"}}]},
            {"design": null}
        ]
    });
    let items = super::sync::items_of_detail("4256497989", &detail);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].sub_barcode, "order:4256497989:1");
    assert_eq!(items[0].order_name.as_deref(), Some("Clock"));
    assert_eq!(items[0].refs, [("design", "https://x/a.png".to_string())]);
    assert!(items[1].refs.is_empty());
}

#[tokio::test]
async fn only_one_sync_is_queued() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    assert!(request_sync(&db).await.unwrap());
    assert!(!request_sync(&db).await.unwrap());
}

#[tokio::test]
async fn an_order_fetched_by_code_survives_a_queue_sync() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    let item = || NewOrder {
        pw_order_id: Some("42".into()),
        ..order("order:42:1", &["red"])
    };
    store::pin_order(&db, "42", &[item()]).await.unwrap();
    store::pin_order(&db, "42", &[item()]).await.unwrap();
    store::replace_orders(&db, &[order("A", &["green"])])
        .await
        .unwrap();

    let listed = store::orders(&db).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed[0].pinned);
    assert_eq!(listed[1].sub_barcode, "A");
    assert_eq!(store::counts(&db).await.unwrap().orders, 1);

    store::unpin_order(&db, "42").await.unwrap();
    assert_eq!(store::orders(&db).await.unwrap().len(), 1);
}

/// Strings read from real artwork and photos.
#[test]
fn words_of_an_artwork_are_found_despite_reading_errors() {
    let find = |art: &str, photo: &str| {
        Haystack::new(photo)
            .find(&text_match::words(art))
            .map(|(words, _)| words.join(" "))
    };
    assert_eq!(find("ISAMARIE", "LISAMARIE\n2026"), Some("ISAMARIE".into()));
    assert_eq!(find("Hennifer", "Jennifer"), Some("Hennifer".into()));
    assert_eq!(find("ALSAMARIE", "LISAMARIE"), Some("ALSAMARIE".into()));
    // Ornaments read as another script do not dilute the name.
    assert_eq!(
        find("8\" | CFARLEY | #enteрutуp pen", "FARLEY"),
        Some("CFARLEY".into())
    );
    assert_eq!(
        find("Karen & Don 1977", "KAREN&DON\nest. 1977"),
        Some("Karen Don 1977".into())
    );
    // One common word out of several, or three letters, is not a match.
    let home = "NEW HOME NEW MEMORIES NEW BEGINNINGS";
    assert_eq!(find(home, "My Travel Memaries"), None);
    assert_eq!(find(home, "DUW HOMES"), None);
    assert_eq!(find("Right UPE", "UPE"), None);
    assert_eq!(find("MASON", "MAMA"), None);
    assert_eq!(find("Est 1977", "1978"), None);
    // Sheet words and dimensions are not searched for.
    assert!(text_match::words("Left 12\" 10\" 8\" 6 in").is_empty());
    // Sizes, paint codes and the colour names beside them are not part of the product.
    assert!(
        text_match::words("120 cm\n(100 mm) 118\"\n10 in\nTDP141 GY24\ngreen\ngreen").is_empty()
    );
    assert_eq!(
        text_match::words("The Green Family\nsince 2019 in Texas\nGB18"),
        ["The", "Green", "Family", "since", "2019", "Texas"]
    );
    // An arc loses its spaces and sometimes its last letters.
    let arc = Haystack::new("\u{2312}MEUERFAM\nHOME ICE");
    let wanted = |words: &str| arc.find(&text_match::words(words)).map(|found| found.0);
    assert_eq!(wanted("MEUER").unwrap(), ["MEUER"]);
    assert_eq!(wanted("MEUERFAMILY").unwrap(), ["MEUERFAMILY"]);
    assert!(Haystack::new("MEUERFAM")
        .find(&text_match::words("MEUER"))
        .is_none());
    assert!(!text_match::searchable(&text_match::words("Right &Liz")));
}

/// The system reader on a picture rendered by the system itself.
#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "needs SAMPLE_TEXT_IMAGE"]
async fn system_reader_reads_a_picture() {
    let path = std::env::var("SAMPLE_TEXT_IMAGE").unwrap();
    let image = image::open(path).unwrap();
    println!("{}", SystemTextReader.read(vec![image]).await.unwrap());
}

/// Needs FFmpeg: makes a two second clip and reads its frames back.
#[tokio::test]
#[ignore = "needs ffmpeg"]
async fn reads_frames_from_a_video() {
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    let ffmpeg = super::frames::find_tool("ffmpeg").unwrap();
    let made = std::process::Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=1280x720:duration=2:rate=10",
        ])
        .args(["-c:v", "mpeg4"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(made.success());
    let frames = super::frames::video_frames(&clip).await.unwrap();
    assert_eq!(frames.len(), 6);
    assert_eq!(frames[0].width(), 960);
}

/// Reads artwork and media text into a **copy** of the app database with the system reader and
/// prints what every order with words would be offered. `EVAL_DB`, `MODELS_DIR`, `MEDIA_DIR`,
/// `EVAL_CACHE`.
#[tokio::test]
#[ignore = "needs a copy of a real database"]
async fn preview_text_matches() {
    let var = |name: &str| PathBuf::from(std::env::var(name).unwrap());
    let db = crate::database::open(&var("EVAL_DB")).await.unwrap();
    // The same downloads the app's sync makes; an empty `EVAL_CACHE` fetches every artwork again.
    index_pictures(
        &db,
        &var("EVAL_CACHE"),
        &super::fetch::HttpFetcher::new().unwrap(),
        &super::service::LocalFeatures::new(),
        &SystemTextReader,
        &Progress::default(),
    )
    .await
    .map_err(|_| "pictures")
    .unwrap();
    let started = Instant::now();
    read_media_text(
        &db,
        &var("MEDIA_DIR"),
        &var("EVAL_CACHE"),
        &SystemTextReader,
        &Progress::default(),
    )
    .await
    .map_err(|_| "read")
    .unwrap();
    println!("READ\t{}s", started.elapsed().as_secs());
    let references = store::references(&db).await.unwrap();
    let media = store::media_vectors(&db).await.unwrap();
    let texts: Vec<Haystack> = media.iter().map(|m| Haystack::new(&m.text)).collect();
    for order in store::orders(&db).await.unwrap() {
        let own: Vec<_> = references
            .iter()
            .filter(|r| r.orders.iter().any(|o| o.sub_barcode == order.sub_barcode))
            .collect();
        let words: Vec<Vec<String>> = own
            .iter()
            .map(|r| text_match::words(&r.text))
            .filter(|w| text_match::searchable(w))
            .collect();
        let vectors: Vec<&[f32]> = own
            .iter()
            .flat_map(|r| r.vectors.iter().map(Vec::as_slice))
            .collect();
        let found: Vec<String> = if words.is_empty() {
            vec!["(by appearance)".into()]
        } else {
            rank_by_text(&words, &vectors, &media, &texts, &order.sub_barcode)
                .iter()
                .map(|r| format!("{}[{}]", r.media.info.id, r.words.join(" ")))
                .collect()
        };
        println!(
            "MATCH\t{}\t{}\t{}",
            order.pw_order_id.unwrap_or_default(),
            words.concat().join(" "),
            found.join(" ")
        );
    }
}

/// Runs the real model over a **copy** of the app database and prints the closest media of every
/// order as `sub_barcode <tab> artwork sha <tab> media_id:similarity ...`.
/// `EVAL_DB`, `MODELS_DIR`, `MEDIA_DIR`, `EVAL_CACHE`.
#[tokio::test]
#[ignore = "needs the model and a copy of a real database"]
async fn preview_matches() {
    let var = |name: &str| PathBuf::from(std::env::var(name).unwrap());
    let db = crate::database::open(&var("EVAL_DB")).await.unwrap();
    let embedding = super::service::LocalFeatures::new();
    index_media(
        &db,
        &var("MEDIA_DIR"),
        &var("EVAL_CACHE"),
        &embedding,
        &Progress::default(),
    )
    .await
    .map_err(|_| "index")
    .unwrap();
    let references = store::references(&db).await.unwrap();
    let media = store::media_vectors(&db).await.unwrap();
    for order in store::orders(&db).await.unwrap().into_iter().take(20) {
        let own: Vec<_> = references
            .iter()
            .filter(|r| r.orders.iter().any(|o| o.sub_barcode == order.sub_barcode))
            .collect();
        let vectors: Vec<&[f32]> = own
            .iter()
            .flat_map(|r| r.vectors.iter().map(Vec::as_slice))
            .collect();
        let top: Vec<String> = rank_media(&vectors, &media, &order.sub_barcode)
            .iter()
            .take(5)
            .map(|r| {
                format!(
                    "{}:{:.3}",
                    r.media.info.id,
                    r.similarity.unwrap_or_default()
                )
            })
            .collect();
        let sha = own.first().map_or("-", |r| r.sha256.as_str());
        println!("MATCH\t{}\t{sha}\t{}", order.sub_barcode, top.join(" "));
    }
}

#[test]
fn a_flat_artwork_is_cut_out_without_its_labels() {
    use super::cutout::design_view;
    let grey = image::Rgb([64, 64, 64]);
    let mut art = image::RgbImage::from_pixel(100, 100, grey);
    let mut paint = |xs: std::ops::Range<u32>, ys: std::ops::Range<u32>| {
        for y in ys {
            for x in xs.clone() {
                art.put_pixel(x, y, image::Rgb([10, 90, 200]));
            }
        }
    };
    paint(20..80, 30..90); // the design
    paint(45..55, 5..9); // a dimension label
    let view = design_view(&DynamicImage::ImageRgb8(art)).unwrap();
    assert_eq!((view.width(), view.height()), (60, 60));

    // Not drawn on one flat colour: left alone.
    let busy =
        image::RgbImage::from_fn(50, 50, |x, y| image::Rgb([(x * 5) as u8, (y * 5) as u8, 0]));
    assert!(design_view(&DynamicImage::ImageRgb8(busy)).is_none());
    // Nothing but background.
    let blank = image::RgbImage::from_pixel(50, 50, grey);
    assert!(design_view(&DynamicImage::ImageRgb8(blank)).is_none());
}

/// Real cut-outs on this machine. `SAMPLE_TEXT_IMAGE`: a photo of a product.
#[test]
#[ignore = "needs SAMPLE_TEXT_IMAGE"]
fn system_cuts_the_subject_out_of_a_photo() {
    let image = image::open(std::env::var("SAMPLE_TEXT_IMAGE").unwrap()).unwrap();
    let view = super::cutout::photo_view(&image).unwrap();
    println!(
        "{}x{} -> {}x{}",
        image.width(),
        image.height(),
        view.width(),
        view.height()
    );
}

#[tokio::test]
async fn queue_takes_qc_error_orders_and_reopens_uploaded_ones() {
    use crate::industry::dto::permission;
    use crate::industry::mock::{sample_user, MockIndustryClient};
    use crate::industry::IndustryClient;

    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    // PW2 was uploaded from here, then rejected by CRM.
    sqlx::query("INSERT INTO uploaded_orders (pw_order_id, finished) VALUES ('PW2', 1)")
        .execute(&db)
        .await
        .unwrap();
    let mock = MockIndustryClient::new();
    mock.add_account(
        "media@example.test",
        "pw",
        sample_user(&[permission::ORDERS_READ]),
    );
    let token = mock.login("media@example.test", "pw").await.unwrap().token;
    let item = |code: &str, pw: &str, status: &str| {
        serde_json::from_value(
            serde_json::json!({ "subBarcode": code, "pwOrderId": pw, "status": status }),
        )
        .unwrap()
    };
    mock.set_pending(vec![
        item("SB1", "PW1", "finish"),
        item("SB2", "PW2", "qc-error"),
    ]);

    super::sync::refresh_queue(&db, &mock, &token)
        .await
        .unwrap();

    let listed: Vec<String> =
        sqlx::query_scalar("SELECT sub_barcode FROM artwork_orders ORDER BY position")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(listed, ["SB1", "SB2"]);
}

#[tokio::test]
async fn new_feature_version_reindexes_cached_sheet_from_full_image_without_downloading() {
    struct Capture(std::sync::Mutex<Vec<(u32, u32)>>);
    #[async_trait]
    impl Embedding for Capture {
        async fn embed(&self, images: Vec<DynamicImage>) -> Result<Vec<Vec<f32>>, EmbedError> {
            *self.0.lock().unwrap() = images.iter().map(|im| (im.width(), im.height())).collect();
            Ok(images.iter().map(|_| vec![0.125; 64]).collect())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("app.sqlite"))
        .await
        .unwrap();
    store::replace_orders(&db, &[order("SB1", &["red"])])
        .await
        .unwrap();
    let sha = "cached-sheet";
    sqlx::query("INSERT INTO artwork_files(url,state,sha256) VALUES('red','ready',?)")
        .bind(sha)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO artwork_embeddings(sha256,model_version,vector,view_count) VALUES(?,'xfeat-only-v2-512px-192pts-top3-ransac1',?,1)")
        .bind(sha).bind(vec![0u8;256]).execute(&db).await.unwrap();
    store::save_artwork_text(&db, sha, "").await.unwrap();
    std::fs::write(super::sync::thumb_path(dir.path(), sha), png([255, 0, 0])).unwrap();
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
    image
        .save_with_format(
            super::sync::full_artwork_path(dir.path(), sha),
            ImageFormat::Png,
        )
        .unwrap();
    let embedding = Capture(Default::default());
    let fetcher = FakeFetcher(Default::default());
    index_pictures(
        &db,
        dir.path(),
        &fetcher,
        &embedding,
        &ColourReader,
        &Progress::default(),
    )
    .await
    .unwrap();
    let dimensions = embedding.0.lock().unwrap();
    assert_eq!(dimensions[0], (400, 400));
    assert!(dimensions.len() >= 4 && dimensions.len() <= 6);
    assert!(fetcher.0.lock().unwrap().is_empty());
    assert_eq!(
        store::wanted(&db).await.unwrap()[0].embedded_sha.as_deref(),
        Some(sha)
    );
}

#[test]
fn a_design_view_drops_plain_workshop_parts_only_beside_a_coloured_design() {
    use super::cutout::design_view;
    let sheet = |design: [u8; 3]| {
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(400, 400, |x, y| {
            let inside = |l, t, r, b| x >= l && x < r && y >= t && y < b;
            image::Rgb(if inside(80, 40, 320, 220) {
                design
            } else if inside(80, 280, 320, 340) {
                [5, 5, 5]
            } else {
                [96, 96, 96]
            })
        }))
    };
    let coloured = design_view(&sheet([200, 120, 40])).unwrap();
    assert_eq!((coloured.width(), coloured.height()), (240, 180));
    // An all-black product keeps every large part, as before.
    let black = design_view(&sheet([10, 10, 10])).unwrap();
    assert_eq!((black.width(), black.height()), (240, 300));
}
