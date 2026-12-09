# ADR 0014 — Offline Latin OCR on Windows/Linux

Date: 2026-12-08

Status: engine superseded by [ADR 0015](0015-ppocr.md) on 2026-12-09.

## Decision

Use published ocrs 0.14.0 with only the ONNX feature on non-macOS targets.
It shares RTen 0.28 with XFeat. macOS retains Apple Vision. Enable ocrs as a
dev dependency so the portable inference path is tested on the development Mac.

The upstream text detection and recognition ONNX models are embedded in the
non-macOS executable, so OCR works offline and independently of the working
directory. The app requires no Python installation. Provenance, checksums and
licenses are in src-tauri/resources/ocrs and license notices ship in the bundle.
The model license is CC BY-SA 4.0; the engine is MIT OR Apache-2.0.

Initialize one reusable engine lazily. Serialize requests asynchronously, run CPU
inference in spawn_blocking, composite transparency on white and cap image sides
at 2048 pixels. Process photo/video frame batches sequentially. Do not log their
recognized contents. Model/inference errors use the existing ARTWORK_OCR_FAILED
path; XFeat remains the appearance fallback and no result auto-confirms an order.

Use the existing text persistence, text matching, progressive indexing and OCR
counters. Non-macOS previously skipped OCR, so missing cached text is naturally
processed on the next scan. No database migration is required.

## Verification

Focused tests exercise the actual bundled models on a synthetic English title
and order code, verify the existing text matcher accepts the recognized title
and rejects an unrelated title, and check transparent/blank input. The Windows
branch also has a system reader test. Cross-compilation verifies Windows code;
runtime accuracy and performance on physical Windows require a separate run.

Synthetic fixtures are not a benchmark for stylized lettering, engraving or
photos. Font/image quality can cause OCR errors; XFeat remains necessary.
