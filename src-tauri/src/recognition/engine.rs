//! Decode barcodes from an image file: pure, blocking and CPU bound.
//!
//! Stage 1 always runs (whole image, then enlarged overlapping tiles) so that a second, smaller code
//! is not missed. Stage 2 (rotation and enhancement) runs only when stage 1 found nothing.

use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::time::{Duration, Instant};

use image::imageops::{self, FilterType};
use image::{DynamicImage, GrayImage, ImageDecoder, ImageReader, Limits, Luma, Rgb, RgbImage};
use imageproc::geometric_transformations::{rotate_about_center, Border, Interpolation};
use rxing::{BarcodeFormat, DecodeHints};

/// Bump the suffix when preprocessing changes.
pub const ENGINE_VERSION: &str = "rxing-0.9/p1";

const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_SIDE: u32 = 12_000;
const MAX_ALLOC: u64 = 384 * 1024 * 1024;
/// Larger images are reduced before the enhancement passes.
const WORK_SIDE: u32 = 2_000;
const EVIDENCE_SIDE: u32 = 1_600;
const MAX_VALUE_CHARS: usize = 512;
/// Code 39 has no check digit: very short reads are usually noise.
const MIN_CODE39_CHARS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct Barcode {
    pub raw_value: String,
    pub format: &'static str,
    /// In the oriented (as displayed) image.
    pub rect: Rect,
}

#[derive(Debug)]
pub struct Scan {
    pub barcodes: Vec<Barcode>,
    pub width: u32,
    pub height: u32,
    pub elapsed: Duration,
    /// Some passes did not run: codes may be missing.
    pub incomplete: bool,
    /// JPEG with the codes framed; only when something was found.
    pub evidence: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanError {
    Missing,
    TooLarge,
    Corrupt,
}

impl ScanError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Missing => "SCAN_FILE_MISSING",
            Self::TooLarge => "SCAN_TOO_LARGE",
            Self::Corrupt => "SCAN_CORRUPT",
        }
    }
}

fn format_name(format: &BarcodeFormat) -> Option<&'static str> {
    Some(match format {
        BarcodeFormat::CODE_128 => "CODE_128",
        BarcodeFormat::CODE_39 => "CODE_39",
        BarcodeFormat::EAN_13 => "EAN_13",
        BarcodeFormat::EAN_8 => "EAN_8",
        BarcodeFormat::QR_CODE => "QR_CODE",
        BarcodeFormat::DATA_MATRIX => "DATA_MATRIX",
        _ => return None,
    })
}

fn hints() -> DecodeHints {
    DecodeHints {
        TryHarder: Some(true),
        PossibleFormats: Some(HashSet::from([
            BarcodeFormat::CODE_128,
            BarcodeFormat::CODE_39,
            BarcodeFormat::EAN_13,
            BarcodeFormat::EAN_8,
            BarcodeFormat::QR_CODE,
            BarcodeFormat::DATA_MATRIX,
        ])),
        ..Default::default()
    }
}

/// Maps a point of a derived image back to the oriented original.
#[derive(Clone, Copy)]
struct Mapping {
    /// Rotation applied to the derived image, radians clockwise, about `centre`.
    angle: f32,
    centre: (f32, f32),
    /// Removed padding.
    pad: (f32, f32),
    scale: f32,
    /// Top left of the region in the original.
    origin: (f32, f32),
}

impl Mapping {
    const IDENTITY: Self = Self {
        angle: 0.0,
        centre: (0.0, 0.0),
        pad: (0.0, 0.0),
        scale: 1.0,
        origin: (0.0, 0.0),
    };

    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let (sin, cos) = (-self.angle).sin_cos();
        let (dx, dy) = (x - self.centre.0, y - self.centre.1);
        let x = self.centre.0 + dx * cos - dy * sin - self.pad.0;
        let y = self.centre.1 + dx * sin + dy * cos - self.pad.1;
        (
            x / self.scale + self.origin.0,
            y / self.scale + self.origin.1,
        )
    }
}

struct Collector {
    found: Vec<Barcode>,
    width: u32,
    height: u32,
    deadline: Instant,
    incomplete: bool,
}

impl Collector {
    fn run(&mut self, image: &GrayImage, mapping: Mapping) {
        if Instant::now() >= self.deadline {
            self.incomplete = true;
            return;
        }
        let (width, height) = image.dimensions();
        let pixels = image.as_raw().clone();
        let decoded = catch_unwind(AssertUnwindSafe(|| {
            rxing::helpers::detect_multiple_in_luma_with_hints(pixels, width, height, &mut hints())
        }));
        let results = match decoded {
            Ok(Ok(results)) => results,
            Ok(Err(_)) => return, // nothing found
            Err(_) => {
                self.incomplete = true;
                return;
            }
        };
        for result in results {
            let Some(format) = format_name(result.getBarcodeFormat()) else {
                continue;
            };
            let value: String = result.getText().chars().take(MAX_VALUE_CHARS).collect();
            if value.is_empty() || (format == "CODE_39" && value.len() < MIN_CODE39_CHARS) {
                continue;
            }
            if self
                .found
                .iter()
                .any(|b| b.format == format && b.raw_value == value)
            {
                continue;
            }
            let points: Vec<(f32, f32)> = result
                .getPoints()
                .iter()
                .map(|p| mapping.apply(p.x, p.y))
                .collect();
            let rect = self.hull(&points);
            self.found.push(Barcode {
                raw_value: value,
                format,
                rect,
            });
        }
    }

    fn hull(&self, points: &[(f32, f32)]) -> Rect {
        let clamp = |v: f32, max: u32| (v.max(0.0) as u32).min(max.saturating_sub(1));
        let fold = |pick: fn(&(f32, f32)) -> f32, max: u32| {
            let low = points.iter().map(pick).fold(f32::MAX, f32::min);
            let high = points.iter().map(pick).fold(f32::MIN, f32::max);
            let low = clamp(low, max);
            (low, clamp(high, max).saturating_sub(low).max(1))
        };
        if points.is_empty() {
            return Rect {
                x: 0,
                y: 0,
                width: self.width,
                height: self.height,
            };
        }
        let (x, width) = fold(|p| p.0, self.width);
        let (y, height) = fold(|p| p.1, self.height);
        Rect {
            x,
            y,
            width,
            height,
        }
    }
}

fn load(path: &Path) -> Result<DynamicImage, ScanError> {
    let size = std::fs::metadata(path)
        .map_err(|_| ScanError::Missing)?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(ScanError::TooLarge);
    }
    let mut reader = ImageReader::open(path)
        .map_err(|_| ScanError::Missing)?
        .with_guessed_format()
        .map_err(|_| ScanError::Corrupt)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let classify = |e: image::ImageError| match e {
        image::ImageError::Limits(_) => ScanError::TooLarge,
        _ => ScanError::Corrupt,
    };
    let mut decoder = reader.into_decoder().map_err(classify)?;
    let orientation = decoder.orientation().map_err(classify)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(classify)?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// Regions of 60% of each side in a 2x2 grid (overlapping), enlarged twice.
fn tiles(gray: &GrayImage, collector: &mut Collector) {
    let (width, height) = gray.dimensions();
    let (tile_w, tile_h) = (width * 3 / 5, height * 3 / 5);
    if tile_w < 100 || tile_h < 100 {
        return;
    }
    let scale: f32 = if width.max(height) <= WORK_SIDE * 2 {
        2.0
    } else {
        1.0
    };
    for (x, y) in [
        (0, 0),
        (width - tile_w, 0),
        (0, height - tile_h),
        (width - tile_w, height - tile_h),
    ] {
        let crop = imageops::crop_imm(gray, x, y, tile_w, tile_h).to_image();
        let enlarged = imageops::resize(
            &crop,
            (tile_w as f32 * scale) as u32,
            (tile_h as f32 * scale) as u32,
            FilterType::Triangle,
        );
        let mapping = Mapping {
            scale,
            origin: (x as f32, y as f32),
            ..Mapping::IDENTITY
        };
        collector.run(&enlarged, mapping);
    }
}

/// Stretch the 2nd..98th percentile to the full range.
fn stretch_contrast(gray: &GrayImage) -> GrayImage {
    let mut histogram = [0u64; 256];
    for pixel in gray.pixels() {
        histogram[usize::from(pixel.0[0])] += 1;
    }
    let total: u64 = histogram.iter().sum();
    let percentile = |target: u64| {
        let mut seen = 0;
        histogram
            .iter()
            .position(|n| {
                seen += n;
                seen >= target
            })
            .unwrap_or(255) as f32
    };
    let (low, high) = (percentile(total / 50), percentile(total - total / 50));
    let range = (high - low).max(1.0);
    let mut out = gray.clone();
    for pixel in out.pixels_mut() {
        pixel.0[0] = ((f32::from(pixel.0[0]) - low) * 255.0 / range).clamp(0.0, 255.0) as u8;
    }
    out
}

fn enhance(gray: &GrayImage, collector: &mut Collector) {
    let (width, height) = gray.dimensions();
    let scale = (WORK_SIDE as f32 / width.max(height) as f32).min(1.0);
    let base = if scale < 1.0 {
        imageops::resize(
            gray,
            ((width as f32 * scale) as u32).max(1),
            ((height as f32 * scale) as u32).max(1),
            FilterType::Triangle,
        )
    } else {
        gray.clone()
    };
    let scaled = Mapping {
        scale,
        ..Mapping::IDENTITY
    };
    if scale < 1.0 {
        collector.run(&base, scaled);
    }
    let contrast = stretch_contrast(&base);
    collector.run(&contrast, scaled);
    let level = imageproc::contrast::otsu_level(&contrast);
    let binary = imageproc::contrast::threshold(
        &contrast,
        level,
        imageproc::contrast::ThresholdType::Binary,
    );
    collector.run(&binary, scaled);
    collector.run(&imageops::unsharpen(&contrast, 1.5, 2), scaled);
    let half = imageops::resize(
        &contrast,
        (contrast.width() / 2).max(1),
        (contrast.height() / 2).max(1),
        FilterType::Triangle,
    );
    collector.run(
        &half,
        Mapping {
            scale: scale / 2.0,
            ..Mapping::IDENTITY
        },
    );

    // Rotate inside a canvas big enough that no corner is cut off.
    let (w, h) = contrast.dimensions();
    let side = (w as f32).hypot(h as f32).ceil() as u32;
    let pad = ((side - w) / 2, (side - h) / 2);
    let mut canvas = GrayImage::from_pixel(side, side, Luma([255]));
    imageops::replace(&mut canvas, &contrast, i64::from(pad.0), i64::from(pad.1));
    for degrees in [45.0_f32, -45.0, 22.5, -22.5, 67.5, -67.5] {
        if Instant::now() >= collector.deadline {
            collector.incomplete = true;
            return;
        }
        let angle = degrees.to_radians();
        let rotated = rotate_about_center(
            &canvas,
            angle,
            Interpolation::Bilinear,
            Border::Constant(Luma([255])),
        );
        collector.run(
            &rotated,
            Mapping {
                angle,
                centre: (side as f32 / 2.0, side as f32 / 2.0),
                pad: (pad.0 as f32, pad.1 as f32),
                scale,
                origin: (0.0, 0.0),
            },
        );
    }
}

fn evidence(image: &DynamicImage, barcodes: &[Barcode]) -> Option<Vec<u8>> {
    let (width, height) = (image.width(), image.height());
    let scale = (EVIDENCE_SIDE as f32 / width.max(height) as f32).min(1.0);
    let mut out: RgbImage = image
        .resize(
            ((width as f32 * scale) as u32).max(1),
            ((height as f32 * scale) as u32).max(1),
            FilterType::Triangle,
        )
        .to_rgb8();
    let (out_w, out_h) = out.dimensions();
    for barcode in barcodes {
        let r = &barcode.rect;
        // 1D points lie on one scan line: give the frame some height.
        let margin = (r.width.max(r.height) / 8).max(8);
        let at = |v: u32, max: u32| ((v as f32 * scale) as u32).min(max - 1);
        let left = at(r.x.saturating_sub(margin), out_w);
        let top = at(r.y.saturating_sub(margin), out_h);
        let right = at(r.x + r.width + margin, out_w);
        let bottom = at(r.y + r.height + margin, out_h);
        for t in 0..3 {
            for x in left..=right {
                out.put_pixel(x, (top + t).min(out_h - 1), Rgb([230, 30, 30]));
                out.put_pixel(x, bottom.saturating_sub(t), Rgb([230, 30, 30]));
            }
            for y in top..=bottom {
                out.put_pixel((left + t).min(out_w - 1), y, Rgb([230, 30, 30]));
                out.put_pixel(right.saturating_sub(t), y, Rgb([230, 30, 30]));
            }
        }
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 80)
        .encode_image(&out)
        .ok()?;
    Some(bytes)
}

/// Blocking: call from a bounded blocking pool. No pass starts after `budget`.
pub fn scan_file(path: &Path, budget: Duration) -> Result<Scan, ScanError> {
    let started = Instant::now();
    let image = load(path)?;
    let gray = image.to_luma8();
    let (width, height) = gray.dimensions();
    let mut collector = Collector {
        found: Vec::new(),
        width,
        height,
        deadline: started + budget,
        incomplete: false,
    };
    collector.run(&gray, Mapping::IDENTITY);
    tiles(&gray, &mut collector);
    if collector.found.is_empty() {
        enhance(&gray, &mut collector);
    }
    let elapsed = started.elapsed();
    let evidence = (!collector.found.is_empty())
        .then(|| evidence(&image, &collector.found))
        .flatten();
    Ok(Scan {
        barcodes: collector.found,
        width,
        height,
        elapsed,
        incomplete: collector.incomplete,
        evidence,
    })
}
