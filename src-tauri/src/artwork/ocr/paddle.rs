//! PP-OCRv6 (PaddleOCR) text detection and recognition, run by the portable ONNX runtime.
//! Detection yields a probability map; each connected patch becomes a rotated box that is
//! straightened and read with CTC decoding.

use std::path::Path;

use image::{imageops::FilterType, GrayImage, Luma, RgbImage};
use imageproc::contours::{find_contours, BorderType};
use imageproc::drawing::draw_polygon_mut;
use imageproc::geometry::min_area_rect;
use rten::{Model, ValueView};
use rten_tensor::prelude::*;
use rten_tensor::Tensor;

use super::TextBlock;

/// Larger pictures are scaled down: the longest side the detector sees.
const DET_MAX_SIDE: u32 = 1600;
const DET_THRESHOLD: f32 = 0.2;
const DET_BOX_SCORE: f32 = 0.45;
const DET_UNCLIP: f32 = 1.4;
const MAX_BOXES: usize = 200;
const REC_HEIGHT: u32 = 48;
const REC_MAX_WIDTH: u32 = 1600;
/// A line read with less certainty is noise from ornaments.
const REC_MIN_SCORE: f32 = 0.5;
/// A patch filling less of its box than this, and large enough, may be lettering along an arc.
const ARC_FILL: f32 = 0.6;
const ARC_PIXELS: usize = 2000;
const MAX_ARCS: usize = 4;
/// Unbent lettering is only believed when read with certainty.
const ARC_MIN_SCORE: f32 = 0.9;

pub struct Engine {
    detection: Model,
    recognition: Model,
    /// Class 0 is the CTC blank, so character `i` is class `i + 1`; the space comes last.
    characters: Vec<String>,
}

type Point = [f32; 2];

/// A rotated box: top-left corner, then the vectors along its width and down its height.
#[derive(Clone, Copy)]
struct Quad {
    origin: Point,
    across: Point,
    down: Point,
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn norm(a: Point) -> f32 {
    a[0].hypot(a[1])
}

impl Engine {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let model = |name: &str| {
            Model::load_file(dir.join(name)).map_err(|error| format!("{name}: {error}"))
        };
        let dictionary = std::fs::read_to_string(dir.join("dict.txt"))
            .map_err(|error| format!("dict.txt: {error}"))?;
        let mut characters: Vec<String> = dictionary
            .split('\n')
            .map(|line| line.trim_end_matches('\r').to_string())
            .collect();
        characters.pop(); // after the final newline
        characters.push(" ".into());
        Ok(Self {
            detection: model("det.onnx")?,
            recognition: model("rec.onnx")?,
            characters,
        })
    }

    /// Lines of text, top to bottom, with boxes in 0..1 of the picture.
    pub fn read(&self, image: &RgbImage) -> Result<Vec<TextBlock>, String> {
        let (quads, _) = self.detect(image)?;
        self.read_quads(image, quads)
    }

    /// `read`, and the text of lettering that runs along an arc.
    pub fn read_with_curves(
        &self,
        image: &RgbImage,
    ) -> Result<(Vec<TextBlock>, Vec<String>), String> {
        let (quads, arcs) = self.detect(image)?;
        let mut curved = Vec::new();
        for arc in arcs {
            let Some(strip) = unbend(image, &arc) else {
                continue;
            };
            let (text, score) = self.recognise(&strip)?;
            if score >= ARC_MIN_SCORE && !text.trim().is_empty() {
                curved.push(text.trim().to_string());
            }
        }
        Ok((self.read_quads(image, quads)?, curved))
    }

    fn read_quads(&self, image: &RgbImage, mut quads: Vec<Quad>) -> Result<Vec<TextBlock>, String> {
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 {
            return Err("empty image".into());
        }
        quads.sort_by(|a, b| {
            (a.origin[1], a.origin[0])
                .partial_cmp(&(b.origin[1], b.origin[0]))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut out = Vec::new();
        for quad in quads {
            let (text, score) = self.recognise(&straighten(image, &quad))?;
            let text = text.trim().to_string();
            if text.is_empty() || score < REC_MIN_SCORE {
                continue;
            }
            let corners = [
                [0.0, 0.0],
                [quad.across[0], quad.across[1]],
                [quad.down[0], quad.down[1]],
                [quad.across[0] + quad.down[0], quad.across[1] + quad.down[1]],
            ]
            .map(|v| [quad.origin[0] + v[0], quad.origin[1] + v[1]]);
            let bound = |axis: usize, size: u32| {
                let values = corners.map(|c| c[axis].clamp(0.0, size as f32));
                let low = values.iter().copied().fold(f32::MAX, f32::min);
                let high = values.iter().copied().fold(0.0, f32::max);
                (low / size as f32, (high - low) / size as f32)
            };
            let (x, w) = bound(0, width);
            let (y, h) = bound(1, height);
            out.push(TextBlock {
                text,
                x,
                y,
                width: w,
                height: h,
                confidence: Some(score),
            });
        }
        Ok(out)
    }

    /// Boxes of straight lines, and the pixels of patches that bend.
    fn detect(&self, image: &RgbImage) -> Result<(Vec<Quad>, Vec<Vec<Point>>), String> {
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 {
            return Err("empty image".into());
        }
        let scale = (DET_MAX_SIDE as f32 / width.max(height) as f32).min(1.0);
        let side = |v: u32| ((v as f32 * scale / 32.0).round() as u32).max(1) * 32;
        let (w, h) = (side(width), side(height));
        let resized = image::imageops::resize(image, w, h, FilterType::Triangle);
        let (w, h) = (w as usize, h as usize);
        // The models were trained on BGR; mean and deviation apply in that channel order.
        let mean = [0.485, 0.456, 0.406];
        let std = [0.229, 0.224, 0.225];
        let mut input = vec![0f32; 3 * w * h];
        for (i, pixel) in resized.pixels().enumerate() {
            for c in 0..3 {
                input[c * w * h + i] = (f32::from(pixel.0[2 - c]) / 255.0 - mean[c]) / std[c];
            }
        }
        let map = self.run(&self.detection, [1, 3, h, w], &input)?;
        let probability: Vec<f32> = map.iter().copied().collect();
        if probability.len() != w * h {
            return Err("unexpected detector output".into());
        }
        let mask = GrayImage::from_fn(w as u32, h as u32, |x, y| {
            let hit = probability[y as usize * w + x as usize] > DET_THRESHOLD;
            Luma([if hit { 255 } else { 0 }])
        });
        let (back_x, back_y) = (width as f32 / w as f32, height as f32 / h as f32);
        let mut quads = Vec::new();
        let mut arcs = Vec::new();
        for contour in find_contours::<i32>(&mask) {
            if contour.border_type != BorderType::Outer || contour.points.len() < 4 {
                continue;
            }
            let rect = min_area_rect(&contour.points).map(|p| [p.x as f32, p.y as f32]);
            let (a, b) = (norm(sub(rect[1], rect[0])), norm(sub(rect[3], rect[0])));
            if a.min(b) < 3.0 {
                continue;
            }
            if mean_inside(&probability, w, h, &rect) < DET_BOX_SCORE {
                // A bent line leaves most of its box empty; judge it by its own outline.
                if arcs.len() < MAX_ARCS && a * b >= ARC_PIXELS as f32 {
                    let inside = filled(&contour.points);
                    let score = inside
                        .iter()
                        .map(|&(x, y)| probability[y * w + x])
                        .sum::<f32>()
                        / inside.len().max(1) as f32;
                    if inside.len() >= ARC_PIXELS
                        && score >= DET_BOX_SCORE
                        && (inside.len() as f32) < a * b * ARC_FILL
                    {
                        let points = inside
                            .iter()
                            .map(|&(x, y)| [x as f32 * back_x, y as f32 * back_y]);
                        arcs.push(points.collect());
                    }
                }
                continue;
            }
            // The map marks the core of a line; grow it back to the letters' full size.
            let grow = a * b * DET_UNCLIP / (2.0 * (a + b));
            let points = rect.map(|p| [p[0] * back_x, p[1] * back_y]);
            quads.push(upright(points, grow * (back_x + back_y) / 2.0));
            if quads.len() == MAX_BOXES {
                break;
            }
        }
        Ok((quads, arcs))
    }

    fn recognise(&self, line: &RgbImage) -> Result<(String, f32), String> {
        let ratio = line.width() as f32 / line.height() as f32;
        let width = ((REC_HEIGHT as f32 * ratio).ceil() as u32).clamp(16, REC_MAX_WIDTH);
        let resized = image::imageops::resize(line, width, REC_HEIGHT, FilterType::Triangle);
        // Padded to the width the model was trained with.
        let padded = width.max(320) as usize;
        let h = REC_HEIGHT as usize;
        let mut input = vec![0f32; 3 * h * padded];
        for (x, y, pixel) in resized.enumerate_pixels() {
            for c in 0..3 {
                input[c * h * padded + y as usize * padded + x as usize] =
                    f32::from(pixel.0[2 - c]) / 127.5 - 1.0;
            }
        }
        let output = self.run(&self.recognition, [1, 3, h, padded], &input)?;
        let shape = output.shape().to_vec();
        let classes = *shape.last().ok_or("empty recogniser output")?;
        if classes != self.characters.len() + 1 {
            return Err(format!(
                "dictionary has {} characters, model has {classes} classes",
                self.characters.len()
            ));
        }
        let values: Vec<f32> = output.iter().copied().collect();
        let (mut text, mut total, mut count, mut previous) = (String::new(), 0.0, 0, 0);
        for step in values.chunks_exact(classes) {
            let (best, score) = step
                .iter()
                .copied()
                .enumerate()
                .fold((0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a });
            if best != 0 && best != previous {
                text.push_str(&self.characters[best - 1]);
                total += score;
                count += 1;
            }
            previous = best;
        }
        Ok((
            text,
            if count == 0 {
                0.0
            } else {
                total / count as f32
            },
        ))
    }

    fn run(&self, model: &Model, shape: [usize; 4], input: &[f32]) -> Result<Tensor<f32>, String> {
        let view = ValueView::from_shape(shape, input).map_err(|error| error.to_string())?;
        model
            .run_one(view.into(), None)
            .map_err(|error| error.to_string())?
            .try_into()
            .map_err(|_| "unexpected output type".to_string())
    }
}

/// Mean probability inside the box.
fn mean_inside(map: &[f32], width: usize, height: usize, rect: &[Point; 4]) -> f32 {
    let (u, v) = (sub(rect[1], rect[0]), sub(rect[3], rect[0]));
    let (lu, lv) = (norm(u).max(1.0), norm(v).max(1.0));
    let (mut total, mut count) = (0.0, 0u32);
    for i in 0..=lu as usize {
        for j in 0..=lv as usize {
            let (a, b) = (i as f32 / lu, j as f32 / lv);
            let x = (rect[0][0] + u[0] * a + v[0] * b).round() as usize;
            let y = (rect[0][1] + u[1] * a + v[1] * b).round() as usize;
            if x < width && y < height {
                total += map[y * width + x];
                count += 1;
            }
        }
    }
    total / count.max(1) as f32
}

/// Every pixel inside an outline.
fn filled(outline: &[imageproc::point::Point<i32>]) -> Vec<(usize, usize)> {
    let (mut left, mut top, mut right, mut bottom) = (i32::MAX, i32::MAX, 0, 0);
    for p in outline {
        (left, top) = (left.min(p.x), top.min(p.y));
        (right, bottom) = (right.max(p.x), bottom.max(p.y));
    }
    let mut polygon: Vec<_> = outline
        .iter()
        .map(|p| imageproc::point::Point::new(p.x - left, p.y - top))
        .collect();
    // The drawing function rejects a closed ring.
    while polygon.len() > 1 && polygon.first() == polygon.last() {
        polygon.pop();
    }
    let mut canvas = GrayImage::new((right - left + 1) as u32, (bottom - top + 1) as u32);
    draw_polygon_mut(&mut canvas, &polygon, Luma([1]));
    canvas
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0[0] == 1)
        .map(|(x, y, _)| ((x as i32 + left) as usize, (y as i32 + top) as usize))
        .collect()
}

/// The centre of the circle a bent patch follows: first fitted to its middle line, then moved to
/// where the patch is thinnest around it. `None` for a straight patch.
fn centre_of(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let mut columns = std::collections::BTreeMap::<i64, (f64, f64)>::new();
    for p in points {
        let column = columns.entry(p.0.round() as i64).or_default();
        *column = (column.0 + p.1, column.1 + 1.0);
    }
    let line: Vec<(f64, f64)> = columns
        .iter()
        .map(|(x, (sum, count))| (*x as f64, sum / count))
        .collect();
    // The ends of the patch are ragged.
    let line = &line[line.len() / 8..line.len() - line.len() / 8];
    let n = line.len() as f64;
    let mx = line.iter().map(|p| p.0).sum::<f64>() / n;
    let my = line.iter().map(|p| p.1).sum::<f64>() / n;
    let (mut uu, mut uv, mut vv, mut a, mut b) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in line {
        let (u, v) = (p.0 - mx, p.1 - my);
        (uu, uv, vv) = (uu + u * u, uv + u * v, vv + v * v);
        a += u * (u * u + v * v) / 2.0;
        b += v * (u * u + v * v) / 2.0;
    }
    let det = uu * vv - uv * uv;
    if det.abs() < 1e-6 {
        return None;
    }
    let (mut x, mut y) = (mx + (a * vv - b * uv) / det, my + (uu * b - uv * a) / det);

    let sample: Vec<_> = points
        .iter()
        .step_by((points.len() / 3000).max(1))
        .collect();
    let thickness = |x: f64, y: f64| {
        let mut radii: Vec<f64> = sample.iter().map(|p| (p.0 - x).hypot(p.1 - y)).collect();
        radii.sort_by(f64::total_cmp);
        radii[radii.len() * 98 / 100] - radii[radii.len() / 50]
    };
    let mut best = thickness(x, y);
    let mut step = 128.0;
    let mut moves = 0;
    while step >= 2.0 {
        let mut moved = false;
        for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            let (nx, ny) = (x + dx * step, y + dy * step);
            let t = thickness(nx, ny);
            if t < best {
                (best, x, y, moved) = (t, nx, ny, true);
                moves += 1;
            }
        }
        if !moved || moves > 200 {
            step /= 2.0;
            moves = 0;
        }
    }
    Some((x, y))
}

/// The ring segment holding a bent patch, rolled out into a level strip.
fn unbend(image: &RgbImage, patch: &[Point]) -> Option<RgbImage> {
    use std::f64::consts::{PI, TAU};
    let points: Vec<(f64, f64)> = patch
        .iter()
        .map(|p| (f64::from(p[0]), f64::from(p[1])))
        .collect();
    let (cx, cy) = centre_of(&points)?;
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let mut radii: Vec<f64> = points.iter().map(|p| (p.0 - cx).hypot(p.1 - cy)).collect();
    radii.sort_by(f64::total_cmp);
    let (inner, outer) = (radii[radii.len() / 100], radii[radii.len() * 99 / 100]);
    let thick = outer - inner;
    let (inner, outer) = (inner - thick * 0.25, outer + thick * 0.25);
    let middle = (my - cy).atan2(mx - cx);
    let (mut first, mut last) = (0.0f64, 0.0f64);
    for p in &points {
        let turn = ((p.1 - cy).atan2(p.0 - cx) - middle + PI).rem_euclid(TAU) - PI;
        (first, last) = (first.min(turn), last.max(turn));
    }
    let radius = (inner + outer) / 2.0;
    let spare = 0.4 * thick / radius;
    let (first, last) = (first - spare, last + spare);
    let (w, h) = ((last - first) * radius, outer - inner);
    if !(16.0..=4000.0).contains(&w) || !(8.0..=1000.0).contains(&h) {
        return None;
    }
    // Above the centre the text runs clockwise, below it the other way.
    let above = middle.sin() < 0.0;
    let edge = [image.width() as f64 - 1.0, image.height() as f64 - 1.0];
    Some(RgbImage::from_fn(w as u32, h as u32, |i, j| {
        let a = (f64::from(i) + 0.5) / w;
        let b = (f64::from(j) + 0.5) / h;
        let (turn, r) = if above {
            (first + (last - first) * a, outer - (outer - inner) * b)
        } else {
            (last - (last - first) * a, inner + (outer - inner) * b)
        };
        let x = (cx + r * (middle + turn).cos()).clamp(0.0, edge[0]) as f32;
        let y = (cy + r * (middle + turn).sin()).clamp(0.0, edge[1]) as f32;
        image::imageops::interpolate_bilinear(image, x, y).unwrap_or(image::Rgb([255, 255, 255]))
    }))
}

/// Orders the corners so text reads left to right, and grows the box on every side.
fn upright(points: [Point; 4], grow: f32) -> Quad {
    let mut sorted = points;
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let pick = |a: Point, b: Point| if a[1] <= b[1] { (a, b) } else { (b, a) };
    let (top_left, bottom_left) = pick(sorted[0], sorted[1]);
    let (top_right, _) = pick(sorted[2], sorted[3]);
    let across = sub(top_right, top_left);
    let down = sub(bottom_left, top_left);
    let (w, h) = (norm(across).max(1.0), norm(down).max(1.0));
    let (u, v) = ([across[0] / w, across[1] / w], [down[0] / h, down[1] / h]);
    Quad {
        origin: [
            top_left[0] - (u[0] + v[0]) * grow,
            top_left[1] - (u[1] + v[1]) * grow,
        ],
        across: [u[0] * (w + 2.0 * grow), u[1] * (w + 2.0 * grow)],
        down: [v[0] * (h + 2.0 * grow), v[1] * (h + 2.0 * grow)],
    }
}

/// The box cut out and turned level; a tall box is read sideways.
fn straighten(image: &RgbImage, quad: &Quad) -> RgbImage {
    let (w, h) = (
        norm(quad.across).round().max(1.0) as u32,
        norm(quad.down).round().max(1.0) as u32,
    );
    let last = [image.width() as f32 - 1.0, image.height() as f32 - 1.0];
    let cut = RgbImage::from_fn(w, h, |i, j| {
        let (a, b) = ((i as f32 + 0.5) / w as f32, (j as f32 + 0.5) / h as f32);
        let x = (quad.origin[0] + quad.across[0] * a + quad.down[0] * b).clamp(0.0, last[0]);
        let y = (quad.origin[1] + quad.across[1] * a + quad.down[1] * b).clamp(0.0, last[1]);
        image::imageops::interpolate_bilinear(image, x, y)
            .unwrap_or_else(|| *image.get_pixel(x as u32, y as u32))
    });
    if h as f32 >= w as f32 * 1.5 {
        image::imageops::rotate270(&cut)
    } else {
        cut
    }
}
