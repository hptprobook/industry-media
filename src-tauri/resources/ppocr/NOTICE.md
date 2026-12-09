# PP-OCRv6 medium (PaddleOCR)

Text detection and recognition models by the PaddleOCR authors, Apache License 2.0 (`LICENSE.txt`),
used unmodified. Only the files were renamed.

| File | Source (Hugging Face) | Revision |
|---|---|---|
| `det.onnx` | `PaddlePaddle/PP-OCRv6_medium_det_onnx` `inference.onnx` | `61323801669c338b7891481ec7bac61ce31b576a` |
| `rec.onnx` | `PaddlePaddle/PP-OCRv6_medium_rec_onnx` `inference.onnx` | `50c7eacafc52fa7bcf4194e8cd08e46f8558504b` |
| `dict.txt` | `character_dict` from the recognition model's `inference.yml`, one per line | same |

The two `.onnx` files (139 MB) are not in git. Fetch them with `node scripts/fetch-ocr-models.mjs`.
