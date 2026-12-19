#!/usr/bin/env bash
# Модель распознавания (sherpa-onnx streaming zipformer small-ru-vosk, float32, Apache 2.0) → models/asr.
# В git не лежит (90 МБ). Нужны curl, tar и Python с onnx, onnxsim (см. training/README).
#   scripts/fetch_asr_model.sh [python]
set -euo pipefail
PY="${1:-python3}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP="$(mktemp -d)"
NAME=sherpa-onnx-streaming-zipformer-small-ru-vosk-2025-08-16
curl -sSL -o "$TMP/m.tar.bz2" "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/$NAME.tar.bz2"
tar xjf "$TMP/m.tar.bz2" -C "$TMP"
mkdir -p "$ROOT/models/asr"
cp "$TMP/$NAME"/{encoder.onnx,decoder.onnx,joiner.onnx,tokens.txt} "$ROOT/models/asr/"
# N = 1 и свёртка форм — иначе tract не выводит формы (Range) и долго оптимизирует.
"$PY" -I "$ROOT/training/tools/asr_fix_batch.py" "$ROOT/models/asr"
ONNXSIM_FIXED_POINT_ITERS=1000 "$PY" -I -c "
import onnx, sys
from onnxsim import simplify
p = sys.argv[1] + '/encoder.onnx'
m, ok = simplify(onnx.load(p)); assert ok
del m.graph.value_info[:]
onnx.save(m, p)
print('encoder упрощён:', len(m.graph.node), 'узлов')" "$ROOT/models/asr"
rm -rf "$TMP"
