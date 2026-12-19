#!/usr/bin/env bash
# Prepare the Russian April voice for the PRO APK. Requires Python with onnx.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
python_bin="${PYTHON:-python3}"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
base='https://huggingface.co/rraaww/ru_piper/resolve/ba4a8c784ff536f71e4dd48bd6815092fb02cd65'
curl -fsSL "$base/ru_RU-april420-medium.onnx" -o "$tmp/april.onnx"
curl -fsSL "$base/ru_RU-april420-medium.onnx.json" -o "$tmp/april.onnx.json"
curl -fsSL "$base/README.md" -o "$tmp/README.md"
(
  cd "$tmp"
  sha256sum -c <<'CHECKSUM'
ad4d87a0c259a33d4afce03aa961e1f2c2d5c14ac769876729a91dab98184634  april.onnx
dd8369fc866268211807d119215033a4189113bc7384df34075e03c8bed1bb01  april.onnx.json
CHECKSUM
)
"$python_bin" "$root/training/tools/piper_split.py" "$tmp/april.onnx" "$tmp"
"$python_bin" - "$tmp" <<'PY'
import json
import sys
from pathlib import Path

directory = Path(sys.argv[1])
config = json.loads((directory / "april.onnx.json").read_text())
assert config["audio"]["sample_rate"] == 22050 and config["num_speakers"] == 1
phonemes = sorted(config["phoneme_id_map"].items(), key=lambda entry: entry[1][0])
assert all(len(ids) == 1 for _, ids in phonemes)
(directory / "tokens.txt").write_text(
    "".join(f"{symbol} {ids[0]}\n" for symbol, ids in phonemes), encoding="utf-8"
)
(directory / "MODEL_CARD.md").write_text(
    "Source: https://huggingface.co/rraaww/ru_piper · ru_RU-april420-medium\n\n"
    + (directory / "README.md").read_text(encoding="utf-8"),
    encoding="utf-8",
)
PY
mkdir -p "$root/models/tts-april"
cp "$tmp"/{piper_enc.onnx,piper_dec.onnx,tokens.txt,MODEL_CARD.md} "$root/models/tts-april/"
