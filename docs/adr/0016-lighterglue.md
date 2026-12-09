# 0016 — XFeat with native LighterGlue

Status: matcher-only acceptance superseded by [ADR0017](0017-conservative-artwork-consensus.md), 2026-12-09. The initial rollout below produced false positives on real orders.

The user accepted the extra CPU cost after a local benchmark. Keep XFeat extraction at512px,
192 descriptors, and replace mutual nearest neighbours with the official learned LighterGlue.
All competing orders use the same matcher; there is no fallback to an incomparable MNN score.

Use embedded ONNX on the existing RTen CPU runtime. The six-layer, single-head,96D FP32 network
runs all layers without adaptive pruning/early stopping. Inputs contain only real points and
image dimensions, with dynamic counts4..192; no artificial padding. The export keeps trained
weights and expands attention/rotary operations into portable operators. Rust filters mutual
best pairs with confidence strictly >0.1. RANSAC remains unchanged: ≥12inliers, ≥35% agreement,
≥8% coverage in both views. Closer crops still need ≥30inliers and ≥60% agreement.

Features now retain original image dimensions for positional normalization. Version
`xfeat-lg-v5-coloured-parts-512px-192pts-fixed6-conf01-viewtop3-ransac1` invalidates previous
summary/detail caches and evidence. Existing manual confirmations/rejections and uploads retain
their ownership. New automatic scores never read old matcher evidence. A model/inference error
propagates to the exhaustive scan barrier before any new automatic upload.

The model is serialized behind one mutex to bound simultaneous inference. Zoom localization
returns both image regions from one RANSAC pass, avoiding a reverse learned inference.
There is no Python dependency or new native runtime library in the shipped application.

Verification: reproducible byte-identical ONNX export, full ONNX checker,43 native/PyTorch parity
cases (40 image-view pairs plus varying point counts), exact mutual correspondence parity,
embedded golden positive/negative fixture, extracted-image self-match and full local Rust suite.
The real octopus sheet regression verifies both fresh PNG and cached JPEG and rejects the four
unrelated package photographs. These local samples do not establish production error rates.
The fixed model is different from the original adaptive-pruning benchmark, so its inlier counts
and timings must be measured independently. No installer or cross-platform binary was built.

Reproduction and model/license provenance: `scripts/prepare-lighterglue.py`,
`src-tauri/resources/lighterglue/NOTICE.md`. Raw investigation and local measurements are in
`tasks/december/20261209_lighterglue_integration/` at the workspace root.
