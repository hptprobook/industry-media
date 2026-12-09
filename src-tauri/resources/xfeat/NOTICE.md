# XFeat

XFeat: Accelerated Features for Lightweight Image Matching, CVPR 2024.
Guilherme Potje, Felipe Cadar, Andre Araujo, Renato Martins, Erickson R. Nascimento.

Upstream: https://github.com/verlab/accelerated_features (Apache-2.0).
ONNX export: https://github.com/DavideCatto/XFeat-ONNX (Apache-2.0).
Model: release V1.0.0, xfeat_dense.onnx; renamed model.onnx.
Upstream SHA-256: f8da91401acdd6e84f950456a12a3a5ab20af4e2fdf69269811c7759744a0660
Bundled SHA-256: a701f6961e1346c7c487f27ecd802453107d549b4b0066499c2f83a8da83cd38
Modification: the int64 Constant feeding TopK is reduced from 4096 to 192. Learned weights
are unchanged. This bounds the output and supports smaller images (minimum input 128x128).
Reproduction: scripts/prepare-xfeat.py in the application source.
Source: https://github.com/DavideCatto/XFeat-ONNX/releases/tag/V1.0.0

The application performs its own bounded-resolution preprocessing, descriptor normalization,
learned LighterGlue matching and deterministic geometric verification. See ../lighterglue/NOTICE.md.
