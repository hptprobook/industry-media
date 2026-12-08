# Portable OCR

Engine: ocrs 0.14.0 by Robert Knight, https://github.com/robertknight/ocrs
Engine license: MIT OR Apache-2.0 (texts included).
Runtime: the same RTen 0.28 used for XFeat. No Python or external OCR executable.

Models: text-detection.onnx and text-recognition.onnx, distributed by the upstream
ocrs example download script at https://github.com/robertknight/ocrs/blob/main/ocrs/examples/download-models.sh
Downloaded 2026-12-08 without modification:
- https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx
- https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx

Model author: Robert Knight. Model license: CC BY-SA 4.0; full legal text in
MODEL-LICENSE.txt. Model card: https://huggingface.co/robertknight/ocrs .
Training uses HierText and synthetic data; see https://github.com/robertknight/ocrs-models .
These models are embedded in non-macOS executables; macOS continues using Apple Vision.

The test fixture tests/fixtures/ocr-english.png is a synthetic English title/order
code generated locally using Arial; it contains no user/customer image data.
