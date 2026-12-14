# ADR 0015 — PP-OCRv6 medium on Windows/Linux

Date: 2026-12-09

Status: superseded by [ADR 0019](0019-vilao-vision-model.md) on 2026-12-14. The local OCR and its models were removed.

## Context

ocrs read the product photos poorly, and misread one digit of an OrderID (4239984191 as
4239084191). A wrong code can send a photo to the wrong order.

## Decision

Replace ocrs with PaddleOCR's PP-OCRv6 medium detection and recognition models (Apache-2.0), run
by the RTen runtime already used for XFeat. No Python and no extra native library. macOS keeps
Apple Vision. `artwork/ocr/paddle.rs` does the pre- and post-processing.

The models (139 MB) are not in git. `scripts/fetch-ocr-models.mjs` downloads pinned revisions and
checks SHA-256; CI runs it before testing and building. `tauri.windows.conf.json` and
`tauri.linux.conf.json` install them as resources, so the macOS bundle does not carry them.

Inference crates are built at `opt-level = 3` in release (about twice as fast as `s`).

On Windows/Linux, text cached from the older engine is deleted once at start (`artwork_texts`,
`media_texts`) and read again by the next scan. `orderid-row-v3` rescans packaging photos not yet
uploaded; manual codes are kept.

## Consequences

- Installer grows by roughly the size of the models.
- Measured on a macOS Intel i9-9980HK: 4.4-5.9 s per packaging photo and about 3 s per sign photo
  (ocrs: 0.3-1.3 s). Peak memory about 1 GB while reading. Windows speed is not measured.
- Curved lettering and unlit script neon can still be missed; XFeat remains the fallback.

## Addendum 2026-12-09 — arcs, doubtful lines, workshop parts

- Detector patches that fail the box score but score ≥ 0.45 on their own outline and fill < 60% of their box are unrolled along a fitted circle and read; kept only at confidence ≥ 0.9. They are stored as lines starting with `⌒` and matched without spaces, tolerating lost trailing letters (`MEUERFAM` ⊃ `MEUER`).
- Media photos only: up to three wide lines read with confidence < 0.9 are cropped and read again (unlit neon). Artwork and packaging OrderID reads never do this.
- Artwork text ignores sizes (`120 cm`, `118"`), paint codes and colour names beside them.
- On a flat-background sheet with colour, the cut-out keeps only coloured parts and sheet panels without colour are dropped (plain black base plates, frames). The original picture is always compared too.
- Engine marker `ppocrv6-medium-curves` and `local_features::VERSION` v4: text and embeddings are rebuilt once after the update.
- Not verified on a real Windows machine; one curved and one unlit-neon sample only.
