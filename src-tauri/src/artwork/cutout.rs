//! A second view of a picture with only the product on white, so that two pictures of the same
//! thing compare by the thing and not by what is behind it. It is compared next to the picture
//! itself, never instead of it: a cut-out that goes wrong must not lose a match.

use image::{DynamicImage, Rgb, RgbImage};

mod hanging;
mod portable;
mod sheet;

/// Largest channel difference from the border colour that still counts as background.
const BACKGROUND_TOLERANCE: u8 = 18;
/// Share of the border that must be background for an artwork to count as drawn on a flat colour.
const FLAT_BORDER: f32 = 0.9;
/// A view with less than this share of non-white pixels says nothing (a white product).
const LEAST_INK: f32 = 0.05;
/// A pixel whose channels differ more than this has colour; black, grey and white do not.
const COLOUR_SPREAD: u8 = 40;
/// A panel of a coloured sheet with less colour than this shows only plain parts.
const LEAST_COLOUR_IN_PANEL: f32 = 0.002;

/// Transparent parts become white.
pub fn on_white(image: &DynamicImage) -> RgbImage {
    let rgba = image.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let mix = |c: u8| ((u16::from(c) * u16::from(a) + 255 * u16::from(255 - a)) / 255) as u8;
        Rgb([mix(r), mix(g), mix(b)])
    })
}

/// Crops to the masked pixels; everything else, and the pale wall seen through cut-out metal,
/// becomes white. `None` when hardly anything is left.
fn product_only(picture: &RgbImage, mask: &[bool]) -> Option<DynamicImage> {
    let width = picture.width() as usize;
    let (mut left, mut top, mut right, mut bottom) = (usize::MAX, usize::MAX, 0, 0);
    for (at, _) in mask.iter().enumerate().filter(|(_, kept)| **kept) {
        let (x, y) = (at % width, at / width);
        (left, top) = (left.min(x), top.min(y));
        (right, bottom) = (right.max(x), bottom.max(y));
    }
    if left > right {
        return None;
    }
    let white = Rgb([255, 255, 255]);
    let mut ink = 0usize;
    let view = RgbImage::from_fn(
        (right - left + 1) as u32,
        (bottom - top + 1) as u32,
        |x, y| {
            let (x, y) = (x + left as u32, y + top as u32);
            let pixel = *picture.get_pixel(x, y);
            let [r, g, b] = pixel.0;
            let (low, high) = (r.min(g).min(b), r.max(g).max(b));
            let pale = low > 150 && high - low < 45;
            if mask[y as usize * width + x as usize] && !pale {
                ink += 1;
                pixel
            } else {
                white
            }
        },
    );
    let share = ink as f32 / (view.width() * view.height()) as f32;
    (share >= LEAST_INK).then_some(DynamicImage::ImageRgb8(view))
}

/// The design of an artwork drawn on one flat colour, without the small labels around it
/// (dimensions) and, when the design has colour, without the plain black parts drawn for the
/// workshop (base plates, frames, side views). `None` for anything else, such as a photographed
/// mock-up.
pub fn design_view(image: &DynamicImage) -> Option<DynamicImage> {
    sheet_design(image).map(|(view, _)| view)
}

/// `design_view`, and whether it kept only the coloured parts.
fn sheet_design(image: &DynamicImage) -> Option<(DynamicImage, bool)> {
    let picture = on_white(image);
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    if width < 2 || height < 2 {
        return None;
    }
    let border: Vec<[u8; 3]> = picture
        .enumerate_pixels()
        .filter(|(x, y, _)| {
            *x == 0 || *y == 0 || *x as usize == width - 1 || *y as usize == height - 1
        })
        .map(|(_, _, p)| p.0)
        .collect();
    let background: [u8; 3] = std::array::from_fn(|c| {
        let mut values: Vec<u8> = border.iter().map(|p| p[c]).collect();
        values.sort_unstable();
        values[values.len() / 2]
    });
    let differs = |p: &[u8; 3]| (0..3).any(|c| p[c].abs_diff(background[c]) > BACKGROUND_TOLERANCE);
    let flat = border.iter().filter(|p| !differs(p)).count() as f32 / border.len() as f32;
    if flat < FLAT_BORDER {
        return None;
    }
    let ink: Vec<bool> = picture.pixels().map(|p| differs(&p.0)).collect();
    let (mask, decorated) = main_parts(&picture, &ink, true);
    product_only(&picture, &mask).map(|view| (view, decorated))
}

/// Preserve input coordinates for geometric localization while excluding common hardware.
/// A detected bracket without a reliably separated face is not geometric evidence.
pub(crate) fn matching_subject(
    image: &DynamicImage,
) -> Result<Option<(DynamicImage, [u32; 4])>, ()> {
    match hanging::focus(&on_white(image)) {
        hanging::Focus::Absent => Ok(None),
        hanging::Focus::Uncertain => Err(()),
        hanging::Focus::Face { image, bounds } => {
            Ok(Some((DynamicImage::ImageRgb8(image), bounds)))
        }
    }
}
fn suspended_face(image: &DynamicImage) -> Result<Option<DynamicImage>, ()> {
    matching_subject(image).map(|found| {
        found.map(|(image, [x0, y0, x1, y1])| image.crop_imm(x0, y0, x1 - x0, y1 - y0))
    })
}

/// Keep the original, its cutout, and at most four separate panels from a design sheet.
pub fn artwork_views(image: DynamicImage) -> Vec<DynamicImage> {
    match suspended_face(&image) {
        Ok(Some(face)) => return vec![face],
        Err(()) => return vec![image], // extractor withholds uncertain hardware-only evidence
        Ok(None) => {}
    }
    let mut extra = Vec::new();
    let mut panels = sheet::views(&image);
    if let Some((view, decorated)) = sheet_design(&image) {
        extra.push(view);
        // A panel holding only workshop parts would match any similar frame.
        if decorated {
            panels.retain(|panel| coloured_share(&on_white(panel)) >= LEAST_COLOUR_IN_PANEL);
        }
    }
    extra.extend(panels);
    let mut views = vec![image];
    views.extend(extra);
    views
}

fn coloured(pixel: &Rgb<u8>) -> bool {
    let [r, g, b] = pixel.0;
    r.max(g).max(b) - r.min(g).min(b) > COLOUR_SPREAD
}

fn coloured_share(picture: &RgbImage) -> f32 {
    let count = picture.pixels().filter(|p| coloured(p)).count();
    count as f32 / picture.pixels().len().max(1) as f32
}

struct Block {
    pixels: usize,
    coloured: usize,
    /// Of the surrounding box.
    area: usize,
}

impl Block {
    fn decorated(&self) -> bool {
        self.coloured * 50 >= self.pixels
    }
}

/// Keeps the connected block that spans the largest box and the others of a similar weight. With
/// `prefer_colour` (drawings, not photos), when a large block has colour only coloured blocks are
/// kept, and the second value is true if that dropped a plain one.
fn main_parts(picture: &RgbImage, ink: &[bool], prefer_colour: bool) -> (Vec<bool>, bool) {
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let mut label = vec![0usize; ink.len()];
    // Block `n` at `n - 1`.
    let mut blocks: Vec<Block> = Vec::new();
    let mut stack = Vec::new();
    for start in 0..ink.len() {
        if !ink[start] || label[start] != 0 {
            continue;
        }
        let id = blocks.len() + 1;
        label[start] = id;
        stack.push(start);
        let (mut pixels, mut colour) = (0, 0);
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        while let Some(at) = stack.pop() {
            let (x, y) = (at % width, at / width);
            pixels += 1;
            colour += usize::from(coloured(picture.get_pixel(x as u32, y as u32)));
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x), bottom.max(y));
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let next = ny * width + nx;
                    if ink[next] && label[next] == 0 {
                        label[next] = id;
                        stack.push(next);
                    }
                }
            }
        }
        blocks.push(Block {
            pixels,
            coloured: colour,
            area: (right - left + 1) * (bottom - top + 1),
        });
    }
    let Some(main) = (0..blocks.len()).max_by_key(|&i| blocks[i].area) else {
        return (vec![false; ink.len()], false);
    };
    let weighty = |i: usize| i == main || blocks[i].pixels * 5 >= blocks[main].pixels;
    // A small coloured mark must not push a black product out of the view.
    let by_colour = prefer_colour
        && blocks
            .iter()
            .any(|b| b.decorated() && b.area * 25 >= ink.len());
    let keep: Vec<bool> = (0..blocks.len())
        .map(|i| weighty(i) && (!by_colour || blocks[i].decorated()))
        .collect();
    let dropped = by_colour && (0..blocks.len()).any(|i| weighty(i) && !blocks[i].decorated());
    let mask = label.iter().map(|&id| id > 0 && keep[id - 1]).collect();
    (mask, dropped)
}

/// macOS 14+ prefers Vision; other platforms (or a failed Vision request) use the portable
/// border-connected background remover. The original picture is always embedded too.
pub fn photo_view(image: &DynamicImage) -> Option<DynamicImage> {
    match suspended_face(image) {
        Ok(Some(face)) => return Some(face),
        Err(()) => return None,
        Ok(None) => {}
    }

    #[cfg(target_os = "macos")]
    {
        let picture = on_white(image);
        if let Some(view) =
            vision::subject_mask(&picture).and_then(|mask| product_only(&picture, &mask))
        {
            return Some(view);
        }
    }
    portable::view(image)
}

#[cfg(target_os = "macos")]
mod vision {
    use std::ffi::c_void;
    use std::io::Cursor;

    use image::codecs::jpeg::JpegEncoder;
    use image::RgbImage;
    use objc2::encode::{Encoding, RefEncode};
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{msg_send, AnyThread};
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSError};
    use objc2_vision::{
        VNGenerateForegroundInstanceMaskRequest, VNImageOption, VNImageRequestHandler, VNRequest,
    };

    /// `CVPixelBufferRef` points at this. Only the few calls below are needed, so Core Video is
    /// declared here instead of adding a bindings crate.
    #[repr(C)]
    struct CVBuffer {
        _private: [u8; 0],
    }

    // SAFETY: matches the Objective-C encoding of `CVPixelBufferRef`.
    unsafe impl RefEncode for CVBuffer {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CVBuffer", &[]));
    }

    const READ_ONLY: u64 = 1;
    /// `kCVPixelFormatType_OneComponent32Float`, "L00f".
    const ONE_FLOAT: u32 = u32::from_be_bytes(*b"L00f");

    #[link(name = "CoreVideo", kind = "framework")]
    extern "C" {
        fn CVPixelBufferLockBaseAddress(buffer: *mut CVBuffer, flags: u64) -> i32;
        fn CVPixelBufferUnlockBaseAddress(buffer: *mut CVBuffer, flags: u64) -> i32;
        fn CVPixelBufferGetBaseAddress(buffer: *mut CVBuffer) -> *const c_void;
        fn CVPixelBufferGetBytesPerRow(buffer: *mut CVBuffer) -> usize;
        fn CVPixelBufferGetWidth(buffer: *mut CVBuffer) -> usize;
        fn CVPixelBufferGetHeight(buffer: *mut CVBuffer) -> usize;
        fn CVPixelBufferGetPixelFormatType(buffer: *mut CVBuffer) -> u32;
        fn CVPixelBufferRelease(buffer: *mut CVBuffer);
    }

    /// One flag per pixel; `None` when there is no clear subject or the system cannot tell.
    pub fn subject_mask(picture: &RgbImage) -> Option<Vec<bool>> {
        AnyClass::get(c"VNGenerateForegroundInstanceMaskRequest")?;
        let mut jpeg = Cursor::new(Vec::new());
        JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(picture)
            .ok()?;
        autoreleasepool(|_| {
            let data = NSData::with_bytes(jpeg.get_ref());
            let options = NSDictionary::<VNImageOption, AnyObject>::new();
            let handler = VNImageRequestHandler::initWithData_options(
                VNImageRequestHandler::alloc(),
                &data,
                &options,
            );
            // SAFETY: the class exists (checked above).
            let request = unsafe { VNGenerateForegroundInstanceMaskRequest::new() };
            let requests: Retained<NSArray<VNRequest>> =
                NSArray::from_slice(&[request.as_ref() as &VNRequest]);
            handler.performRequests_error(&requests).ok()?;
            // SAFETY: read after the request was performed.
            let found = unsafe { request.results() }?.firstObject()?;
            let instances = unsafe { found.allInstances() };
            let mut error: *mut NSError = std::ptr::null_mut();
            // SAFETY: the selector returns a +1 `CVPixelBufferRef` or null; released below.
            let buffer: *mut CVBuffer = unsafe {
                msg_send![
                    &*found,
                    generateScaledMaskForImageForInstances: &*instances,
                    fromRequestHandler: &*handler,
                    error: &mut error,
                ]
            };
            if buffer.is_null() {
                return None;
            }
            let mask = read(buffer, picture.width() as usize, picture.height() as usize);
            // SAFETY: balances the +1 reference returned above.
            unsafe { CVPixelBufferRelease(buffer) };
            mask
        })
    }

    fn read(buffer: *mut CVBuffer, width: usize, height: usize) -> Option<Vec<bool>> {
        // SAFETY: `buffer` is a live pixel buffer; its size and format are checked before any
        // pixel is read, and it stays locked while read.
        unsafe {
            if CVPixelBufferGetWidth(buffer) != width
                || CVPixelBufferGetHeight(buffer) != height
                || CVPixelBufferGetPixelFormatType(buffer) != ONE_FLOAT
                || CVPixelBufferLockBaseAddress(buffer, READ_ONLY) != 0
            {
                return None;
            }
            let base = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
            let row = CVPixelBufferGetBytesPerRow(buffer);
            let mask = (!base.is_null()).then(|| {
                let mut mask = Vec::with_capacity(width * height);
                for y in 0..height {
                    let line = std::slice::from_raw_parts(base.add(y * row).cast::<f32>(), width);
                    mask.extend(line.iter().map(|v| *v > 0.5));
                }
                mask
            });
            CVPixelBufferUnlockBaseAddress(buffer, READ_ONLY);
            mask
        }
    }
}

/// Separate OCR identities for multi-design sheets, preserving each panel's lettering.
pub(super) fn text_panels(image: &DynamicImage) -> Vec<DynamicImage> {
    if let Ok(Some(face)) = suspended_face(image) {
        return vec![face];
    }
    let panels = sheet::views(image);
    if panels.len() >= 2 {
        panels
    } else {
        vec![image.clone()]
    }
}
