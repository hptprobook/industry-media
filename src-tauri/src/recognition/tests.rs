//! Barcodes are generated with rxing's encoders, composed onto canvases and read back.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use image::{imageops, GrayImage, Luma};
use imageproc::geometric_transformations::{rotate_about_center, Border, Interpolation};
use rxing::{BarcodeFormat, MultiFormatWriter, Writer};
use tokio::sync::Notify;

use super::engine::{scan_file, Scan, ScanError};
use super::{store, RecognitionHandler};
use crate::jobs::{Category, JobEngine, JobHandler};

const BUDGET: Duration = Duration::from_secs(120);

fn code(value: &str, format: BarcodeFormat, width: i32, height: i32) -> GrayImage {
    let matrix = MultiFormatWriter
        .encode(value, &format, width, height)
        .expect("encode");
    GrayImage::from_fn(matrix.getWidth(), matrix.getHeight(), |x, y| {
        Luma([if matrix.get(x, y) { 0 } else { 255 }])
    })
}

fn canvas(width: u32, height: u32, parts: &[(&GrayImage, u32, u32)]) -> GrayImage {
    let mut out = GrayImage::from_pixel(width, height, Luma([255]));
    for (part, x, y) in parts {
        imageops::replace(&mut out, *part, i64::from(*x), i64::from(*y));
    }
    out
}

fn scan(image: &GrayImage) -> Scan {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    image.save(&path).unwrap();
    scan_file(&path, BUDGET).unwrap()
}

fn values(scan: &Scan) -> Vec<&str> {
    let mut values: Vec<&str> = scan.barcodes.iter().map(|b| b.raw_value.as_str()).collect();
    values.sort_unstable();
    values
}

#[test]
fn reads_every_required_format_with_its_position() {
    for (value, format, name, w, h) in [
        (
            "42000000000123",
            BarcodeFormat::CODE_128,
            "CODE_128",
            360,
            100,
        ),
        ("PW-1001", BarcodeFormat::CODE_39, "CODE_39", 360, 100),
        ("4006381333931", BarcodeFormat::EAN_13, "EAN_13", 300, 120),
        ("96385074", BarcodeFormat::EAN_8, "EAN_8", 240, 120),
        ("PWT555", BarcodeFormat::QR_CODE, "QR_CODE", 200, 200),
        ("PW-77", BarcodeFormat::DATA_MATRIX, "DATA_MATRIX", 200, 200),
    ] {
        let mut part = code(value, format, w, h);
        if format == BarcodeFormat::DATA_MATRIX && part.width() < 100 {
            // The Data Matrix writer ignores the size hint and returns one pixel per module.
            part = imageops::resize(
                &part,
                part.width() * 8,
                part.height() * 8,
                imageops::Nearest,
            );
        }
        let result = scan(&canvas(900, 700, &[(&part, 300, 250)]));
        assert_eq!(values(&result), [value], "{name}");
        let found = &result.barcodes[0];
        assert_eq!(found.format, name);
        let (cx, cy) = (
            found.rect.x + found.rect.width / 2,
            found.rect.y + found.rect.height / 2,
        );
        assert!(
            (300..300 + part.width()).contains(&cx) && (250..250 + part.height()).contains(&cy),
            "{name} at {:?}",
            found.rect
        );
        assert!(result.evidence.is_some());
        assert!(!result.incomplete);
    }
}

#[test]
fn reads_turned_and_faint_codes() {
    let part = code("42000000000123", BarcodeFormat::CODE_128, 360, 120);
    let upright = canvas(700, 700, &[(&part, 170, 290)]);
    for turned in [imageops::rotate90(&upright), imageops::rotate180(&upright)] {
        assert_eq!(values(&scan(&turned)), ["42000000000123"]);
    }
    let tilted = rotate_about_center(
        &upright,
        45f32.to_radians(),
        Interpolation::Bilinear,
        Border::Constant(Luma([255])),
    );
    let result = scan(&tilted);
    assert_eq!(values(&result), ["42000000000123"], "45 degrees");
    let r = &result.barcodes[0].rect;
    assert!(
        (200..500).contains(&(r.x + r.width / 2)) && (200..500).contains(&(r.y + r.height / 2)),
        "mapped back: {r:?}"
    );
    let mut faint = upright.clone();
    for p in faint.pixels_mut() {
        p.0[0] = 110 + p.0[0] / 10;
    }
    assert_eq!(values(&scan(&faint)), ["42000000000123"], "low contrast");
}

#[test]
fn reads_several_codes_in_one_picture() {
    let a = code("42000000000001", BarcodeFormat::CODE_128, 360, 100);
    let b = code("42000000000002", BarcodeFormat::CODE_128, 360, 100);
    let c = code("PW-9", BarcodeFormat::QR_CODE, 180, 180);
    let result = scan(&canvas(
        1400,
        1200,
        &[(&a, 80, 80), (&b, 900, 900), (&c, 1000, 100)],
    ));
    assert_eq!(
        values(&result),
        ["42000000000001", "42000000000002", "PW-9"]
    );
}

#[test]
fn nothing_is_invented_for_a_picture_without_codes() {
    // Noise and stripes, the usual sources of false 1D reads.
    let noisy = GrayImage::from_fn(900, 700, |x, y| {
        let n = x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663);
        Luma([if x < 450 {
            (n >> 7) as u8
        } else if (x / 7) % 2 == 0 {
            30
        } else {
            220
        }])
    });
    let result = scan(&noisy);
    assert!(result.barcodes.is_empty(), "{:?}", result.barcodes);
    assert!(result.evidence.is_none());
}

#[test]
fn bad_files_are_errors_not_panics() {
    let dir = tempfile::tempdir().unwrap();
    let broken = dir.path().join("b.jpg");
    std::fs::write(&broken, [0xFF, 0xD8, 0xFF, 0x00, 0x01]).unwrap();
    assert_eq!(scan_file(&broken, BUDGET).unwrap_err(), ScanError::Corrupt);
    assert_eq!(
        scan_file(Path::new("/no/such.png"), BUDGET).unwrap_err(),
        ScanError::Missing
    );
    let huge = dir.path().join("huge.png");
    GrayImage::new(13_000, 1).save(&huge).unwrap();
    assert_eq!(scan_file(&huge, BUDGET).unwrap_err(), ScanError::TooLarge);
}

#[test]
fn an_exhausted_budget_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    GrayImage::from_pixel(300, 300, Luma([255]))
        .save(&path)
        .unwrap();
    assert!(scan_file(&path, Duration::ZERO).unwrap().incomplete);
}

struct Fixture {
    _dir: tempfile::TempDir,
    db: sqlx::SqlitePool,
    engine: Arc<JobEngine>,
    handler: Arc<RecognitionHandler>,
    media: PathBuf,
    evidence: PathBuf,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    let media = dir.path().join("media");
    let evidence = dir.path().join("evidence");
    std::fs::create_dir_all(&media).unwrap();
    sqlx::query(
        "INSERT INTO telegram_chats (account_id, chat_id, title, kind, monitored)
         VALUES (1, 2, 'Xưởng', 'group', 1)",
    )
    .execute(&db)
    .await
    .unwrap();
    let handler = Arc::new(RecognitionHandler::new(
        db.clone(),
        media.clone(),
        evidence.clone(),
        1,
    ));
    let mut engine = JobEngine::new(db.clone(), Arc::new(Notify::new()));
    engine.register(handler.clone(), 1);
    Fixture {
        _dir: dir,
        db,
        engine: Arc::new(engine),
        handler,
        media,
        evidence,
    }
}

impl Fixture {
    async fn add(&self, id: &str, message: i64, mime: &str) {
        sqlx::query(
            "INSERT INTO telegram_media (id, account_id, chat_id, message_id, message_date,
               media_type, mime_type, local_file_path, download_status)
             VALUES (?, 1, 2, ?, '2026-12-07T00:00:00Z', 'photo', ?, ?, 'completed')",
        )
        .bind(id)
        .bind(message)
        .bind(mime)
        .bind(format!("{id}.png"))
        .execute(&self.db)
        .await
        .unwrap();
    }

    async fn drain(&self) {
        self.handler.schedule().await;
        self.handler.schedule().await; // enqueueing again adds nothing
        while self.engine.run_once(Category::Recognition).await.unwrap() {}
    }
}

#[tokio::test]
async fn backfills_images_once_and_stores_results() {
    let f = fixture().await;
    f.add("with", 1, "image/png").await;
    f.add("broken", 2, "image/png").await;
    f.add("heic", 3, "image/heic").await;
    f.add("video", 4, "video/mp4").await;
    let a = code("42000000000001", BarcodeFormat::CODE_128, 360, 100);
    let b = code("PW-9", BarcodeFormat::QR_CODE, 180, 180);
    canvas(900, 700, &[(&a, 50, 50), (&b, 600, 450)])
        .save(f.media.join("with.png"))
        .unwrap();
    std::fs::write(f.media.join("broken.png"), b"not a picture").unwrap();

    assert_eq!(store::overview(&f.db).await.unwrap().waiting, 3);
    f.drain().await;
    f.drain().await;

    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
        .fetch_one(&f.db)
        .await
        .unwrap();
    assert_eq!(jobs, 3, "videos are not enqueued");
    let o = store::overview(&f.db).await.unwrap();
    assert_eq!(
        (o.waiting, o.scanned, o.with_barcode, o.multiple, o.failed),
        (0, 1, 1, 1, 2)
    );
    let (rows, total) = store::list(&f.db, "multiple", 10, 0).await.unwrap();
    assert_eq!(total, 1);
    let kinds: Vec<&str> = rows[0].barcodes.iter().map(|b| b.kind.as_str()).collect();
    assert_eq!(kinds, ["sub_barcode", "order_code"]);
    assert!(rows[0].has_evidence);
    assert!(f.evidence.join("recognition/with.jpg").is_file());
    let (failed, _) = store::list(&f.db, "failed", 10, 0).await.unwrap();
    let mut errors: Vec<_> = failed.iter().filter_map(|r| r.error_code.clone()).collect();
    errors.sort();
    assert_eq!(errors, ["SCAN_CORRUPT", "SCAN_UNSUPPORTED"]);

    // A failure never overwrites a successful scan.
    store::save_unscanned(&f.db, "with", "failed", "JOB_CANCELLED")
        .await
        .unwrap();
    assert_eq!(store::overview(&f.db).await.unwrap().scanned, 1);
}

/// Measurement on real pictures, read only. Run with:
/// `BARCODE_SAMPLE_DIR=… cargo test --lib sample_directory -- --ignored --nocapture`
#[test]
#[ignore = "needs BARCODE_SAMPLE_DIR"]
fn sample_directory() {
    fn images(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                images(&path, out);
            } else if path
                .extension()
                .is_some_and(|e| ["jpg", "png", "webp"].iter().any(|x| e == *x))
            {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    images(
        Path::new(&std::env::var("BARCODE_SAMPLE_DIR").unwrap()),
        &mut files,
    );
    files.sort();
    let (mut found, mut failed, mut incomplete, mut times) = (0, 0, 0, Vec::new());
    for file in &files {
        match scan_file(file, Duration::from_secs(30)) {
            Ok(scan) => {
                times.push(scan.elapsed.as_millis());
                found += usize::from(!scan.barcodes.is_empty());
                incomplete += usize::from(scan.incomplete);
                for b in &scan.barcodes {
                    println!(
                        "{} {} {} {:?}",
                        file.file_name().unwrap().to_string_lossy(),
                        b.format,
                        b.raw_value,
                        super::parse(&b.raw_value, b.format)
                    );
                }
            }
            Err(e) => {
                failed += 1;
                println!("{} {}", file.display(), e.code());
            }
        }
    }
    times.sort_unstable();
    let at = |p: usize| times.get(times.len() * p / 100).copied().unwrap_or(0);
    println!(
        "files={} with_barcode={found} failed={failed} incomplete={incomplete} p50={}ms p95={}ms max={}ms",
        files.len(),
        at(50),
        at(95),
        times.last().copied().unwrap_or(0)
    );
}
