// Downloads the pinned PP-OCRv6 medium models and refuses anything with another checksum.
// Keep in step with src-tauri/resources/ppocr/NOTICE.md.
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { rename, rm } from "node:fs/promises";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { fileURLToPath } from "node:url";

const MODELS = [
  {
    file: "det.onnx",
    repo: "PP-OCRv6_medium_det_onnx",
    revision: "61323801669c338b7891481ec7bac61ce31b576a",
    sha256: "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1",
  },
  {
    file: "rec.onnx",
    repo: "PP-OCRv6_medium_rec_onnx",
    revision: "50c7eacafc52fa7bcf4194e8cd08e46f8558504b",
    sha256: "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba",
  },
];

async function hashOf(path) {
  const hash = createHash("sha256");
  try {
    await pipeline(createReadStream(path), hash);
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
  return hash.digest("hex");
}

for (const { file, repo, revision, sha256 } of MODELS) {
  const path = fileURLToPath(new URL(`../src-tauri/resources/ppocr/${file}`, import.meta.url));
  if ((await hashOf(path)) === sha256) {
    console.log(`${file}: already present`);
    continue;
  }
  const url = `https://huggingface.co/PaddlePaddle/${repo}/resolve/${revision}/inference.onnx`;
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${file}: HTTP ${response.status}`);
  const part = `${path}.part`;
  await pipeline(Readable.fromWeb(response.body), createWriteStream(part));
  if ((await hashOf(part)) !== sha256) {
    await rm(part);
    throw new Error(`${file}: checksum mismatch`);
  }
  await rename(part, path);
  console.log(`${file}: downloaded`);
}
