# XFeat LighterGlue

Official source and pretrained checkpoint: https://github.com/verlab/accelerated_features
Commit: e92685f57f8318b18725c5c8c0bd28c7fe188d9a (Apache-2.0).
Checkpoint: weights/xfeat-lighterglue.pt
Checkpoint SHA256: 766102df37f11189efe5b0811d1f47c72b22629b79bfabfcfff9d2a2f84654b8
Implementation used for export: Kornia 0.7.3 LightGlue (Apache-2.0),
https://github.com/kornia/kornia/blob/v0.7.3/kornia/feature/lightglue.py

Bundled model SHA256: 756737f312b67a8c9e7ffe1c41d634a2f18dfaf3fdfc6d54cb8aa36515f62510
Reproduce with scripts/prepare-lighterglue.py and its pinned export dependencies.
No Python dependency at runtime; ONNX is embedded in the Rust binary and executed by RTen CPU.

Configuration: input64, descriptor96, six transformer layers, one attention head,
FP32, no early stopping or point pruning. Dynamic real point counts, maximum192 per image.
Coordinates are normalized using the true image dimensions before inference.
The export expands the one-head attention and rotary encoding into portable ONNX operators,
retaining the learned weights. Only the real log assignment matrix is returned;
Rust applies the upstream mutual-best and confidence >0.1 filter. The application independently
requires MNN descriptor geometry/ambiguity evidence and accepts only shared correspondences
through RANSAC with convex-hull support (ADR0017); learned confidence alone never admits a pair.
Computed dustbin outputs, unused extractor tensors and adaptive confidence branches are omitted.
This fixed six-layer configuration differs from the adaptive-pruning research benchmark.

Model/code attribution: Guilherme Potje and the XFeat authors; Paul-Edouard Sarlin,
Philipp Lindenberger and the LightGlue authors; Kornia contributors.
See LICENSE for the Apache-2.0 license.
