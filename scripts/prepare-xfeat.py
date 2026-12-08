"""Reproduce the bundled XFeat model: upstream weights, bounded TopK output (4096 -> 192).

Only the int64 Constant feeding TopK changes. The first 192 descriptors are identical to the
upstream output for supported input sizes; no learned weights or operators are changed.
"""
from pathlib import Path
import hashlib
import struct
import subprocess
import tempfile

SOURCE = "https://github.com/DavideCatto/XFeat-ONNX/releases/download/V1.0.0/xfeat_dense.onnx"
UPSTREAM_SHA = "f8da91401acdd6e84f950456a12a3a5ab20af4e2fdf69269811c7759744a0660"
TARGET = Path(__file__).resolve().parents[1] / "src-tauri/resources/xfeat/model.onnx"
PATTERN = bytes.fromhex("0a0576616c75652a0e080110074a080010000000000000a00104")


def prepare(data: bytes) -> bytes:
    if hashlib.sha256(data).hexdigest() != UPSTREAM_SHA:
        raise ValueError("Upstream model checksum mismatch")
    if data.count(PATTERN) != 1:
        raise ValueError("Expected exactly one TopK int64 Constant")
    replacement = PATTERN.replace(struct.pack("<q", 4096), struct.pack("<q", 192))
    return data.replace(PATTERN, replacement)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        source = Path(directory) / "upstream.onnx"
        subprocess.run(["curl", "-fL", SOURCE, "-o", str(source)], check=True)
        result = prepare(source.read_bytes())
        TARGET.parent.mkdir(parents=True, exist_ok=True)
        TARGET.write_bytes(result)
        print("SHA-256:", hashlib.sha256(result).hexdigest())
