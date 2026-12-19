#!/usr/bin/env bash
# Собирает ядро для телефона и Kotlin-привязки к нему.
#   scripts/build-android.sh <папка вывода> [debug|release]
# В <папка вывода> появятся:
#   jniLibs/arm64-v8a/libjarvis_ffi.so — ядро для телефона
#   kotlin/com/jarvis/core/rust/*.kt     — сгенерированные привязки uniffi
#   assets/models/…                      — модели слуха
set -euo pipefail

OUT="${1:?укажите папку вывода}"
PROFILE="${2:-release}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  # Some build hosts export an SDK placeholder (for example /opt/android-sdk)
  # while the installed NDK lives in the user's SDK. Try the configured SDK
  # first, then the standard user location instead of failing with an empty
  # `ls ... | tail` result.
  for SDK in "${ANDROID_HOME:-}" "$HOME/Android/Sdk"; do
    [ -n "$SDK" ] && [ -d "$SDK/ndk" ] || continue
    candidate="$(find "$SDK/ndk" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -1)"
    if [ -n "$candidate" ]; then
      ANDROID_NDK_HOME="$candidate"
      export ANDROID_NDK_HOME
      break
    fi
  done
fi
[ -d "${ANDROID_NDK_HOME:-}" ] || { echo "NDK не найден (ANDROID_NDK_HOME или $HOME/Android/Sdk/ndk)" >&2; exit 1; }

FLAGS=()
[ "$PROFILE" = release ] && FLAGS+=(--release)
if [ "${JARVIS_STRICT_GIGAAM:-0}" = 1 ]; then
  FLAGS+=(--features jarvis-ffi/strict-gigaam)
fi
if [ "${JARVIS_PRO_WAKE_LEARNING:-0}" = 1 ]; then
  FLAGS+=(--features jarvis-ffi/pro-adaptive-wake)
fi

mkdir -p "$OUT/jniLibs" "$OUT/kotlin"
cargo ndk -t arm64-v8a --platform 29 -o "$OUT/jniLibs" build -p jarvis-ffi "${FLAGS[@]}"

# Host library is only used for metadata. The release profile strips symbols,
# including UniFFI metadata, so generate from the unstripped debug host library.
HOST_FLAGS=()
if [ "${JARVIS_PRO_WAKE_LEARNING:-0}" = 1 ]; then
  HOST_FLAGS+=(--features jarvis-ffi/pro-adaptive-wake)
fi
if [ "${JARVIS_STRICT_GIGAAM:-0}" = 1 ]; then
  HOST_FLAGS+=(--features jarvis-ffi/strict-gigaam)
fi
cargo build -p jarvis-ffi "${HOST_FLAGS[@]}"
TARGET_ROOT="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo run -q -p uniffi-bindgen -- generate \
  --library "$TARGET_ROOT/debug/libjarvis_ffi.so" \
  --language kotlin --no-format --out-dir "$OUT/kotlin"

# Optional native second-pass ASR (Pro supplies the model and Android ORT AAR).
if [ -n "${JARVIS_GIGAAM_AAR:-}" ] && [ -n "${JARVIS_GIGAAM_MODELS:-}" ]; then
  GIGA_TMP="$OUT/gigaam-build"
  mkdir -p "$GIGA_TMP"
  unzip -oq "$JARVIS_GIGAAM_AAR" 'headers/*' 'jni/arm64-v8a/libonnxruntime.so' -d "$GIGA_TMP"
  cp "$GIGA_TMP/jni/arm64-v8a/libonnxruntime.so" "$OUT/jniLibs/arm64-v8a/"
  "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android29-clang++" \
    -std=c++17 -O3 -shared -fPIC -static-libstdc++ -fvisibility=hidden \
    -I"$GIGA_TMP/headers" "$ROOT/native/gigaam.cpp" \
    -L"$GIGA_TMP/jni/arm64-v8a" -lonnxruntime \
    -o "$OUT/jniLibs/arm64-v8a/libjarvis_gigaam.so"
fi

ROOT="${JARVIS_MODEL_ROOT:-$ROOT/../../jarvis-core}"
cd "$ROOT"
# libvosk (wake backend): рядом с libjarvis_ffi.so; грузится в рантайме через libloading.
VOSK_SO="${VOSK_ANDROID_LIB:-}"
if [ -z "$VOSK_SO" ]; then
  for cand in \
    "$ROOT/../.build-tmp/vosk-native/android-arm64-v8a/libvosk.so" \
    "$ROOT/.build-tmp/vosk-native/android-arm64-v8a/libvosk.so"
  do
    if [ -f "$cand" ]; then VOSK_SO="$cand"; break; fi
  done
fi
if [ -n "$VOSK_SO" ]; then
  mkdir -p "$OUT/jniLibs/arm64-v8a"
  cp "$VOSK_SO" "$OUT/jniLibs/arm64-v8a/libvosk.so"
  echo "libvosk: $OUT/jniLibs/arm64-v8a/libvosk.so ($(du -h "$OUT/jniLibs/arm64-v8a/libvosk.so" | cut -f1))"
elif [ "${JARVIS_PRO_WAKE_VOSK:-0}" = 1 ]; then
  echo "ВНИМАНИЕ: нет libvosk.so (VOSK_ANDROID_LIB / .build-tmp/vosk-native/android-arm64-v8a)" >&2
fi

# Модели для приложения (assets/models → при первом запуске копируются в files/models).
rm -rf "$OUT/assets/models" && mkdir -p "$OUT/assets/models/openwakeword" "$OUT/assets/models/silero" "$OUT/assets/models/voice" "$OUT/assets/models/tts" "$OUT/assets/models/g2p"
cp models/openwakeword/{melspectrogram,embedding_model,djarvis_v2}.onnx "$OUT/assets/models/openwakeword/"
# v3 is the trained Russian classifier used by Pro; Free stays on v2.
# Keep the old variable as an alias for existing Pro build scripts.
if [ "${JARVIS_WAKE_V3:-${JARVIS_PRO_WAKE_V3:-0}}" = 1 ]; then
  cp models/openwakeword/djarvis_v3.onnx "$OUT/assets/models/openwakeword/"
fi
# Vosk small-ru для wake (не sherpa ASR). Только по флагу — иначе APK +~45 МБ зря.
if [ "${JARVIS_PRO_WAKE_VOSK:-0}" = 1 ]; then
  VOSK_SRC=""
  for cand in \
    "models/vosk/vosk-model-small-ru-0.22" \
    "models/vosk"
  do
    if [ -d "$cand/am" ] || [ -d "$cand/graph" ] || [ -d "$cand/conf" ]; then
      VOSK_SRC="$cand"
      break
    fi
    if [ -d "$cand/vosk-model-small-ru-0.22" ]; then
      VOSK_SRC="$cand/vosk-model-small-ru-0.22"
      break
    fi
  done
  if [ -n "$VOSK_SRC" ]; then
    mkdir -p "$OUT/assets/models/vosk"
    # -L: следовать symlink на машине сборки.
    cp -aL "$VOSK_SRC" "$OUT/assets/models/vosk/vosk-model-small-ru-0.22"
    # Короткая заметка о лицензии (модель Apache-2.0 у Alphacephei).
    if [ -f "models/vosk/README.md" ]; then
      cp "models/vosk/README.md" "$OUT/assets/models/vosk/README.md"
    fi
    echo "vosk model: $OUT/assets/models/vosk/vosk-model-small-ru-0.22 ($(du -sh "$OUT/assets/models/vosk/vosk-model-small-ru-0.22" | cut -f1))"
  else
    echo "ВНИМАНИЕ: JARVIS_PRO_WAKE_VOSK=1, но нет models/vosk/vosk-model-small-ru-0.22" >&2
  fi
fi
cp models/silero/silero_vad_16k.onnx "$OUT/assets/models/silero/"
cp models/voice/campplus_zh_en.onnx "$OUT/assets/models/voice/"
# NO_TTS=1 omits the default native voice; additional voices can be bundled independently.
if [ "${NO_TTS:-0}" = 1 ]; then
  rm -rf "$OUT/assets/models/tts"
else
  cp models/tts/{piper_enc.onnx,piper_dec.onnx,tokens.txt} "$OUT/assets/models/tts/"
fi
if [ "${NO_TTS:-0}" != 1 ] || [ "${JARVIS_PRO_TTS_APRIL:-0}" = 1 ]; then
  cp models/g2p/accentor.bin "$OUT/assets/models/g2p/"
else
  rm -rf "$OUT/assets/models/g2p"
fi
if [ "${JARVIS_PRO_TTS_APRIL:-0}" = 1 ]; then
  mkdir -p "$OUT/assets/models/tts-april" "$OUT/assets/models/tts-sova"
  cp models/tts-april/{piper_enc.onnx,piper_dec.onnx,tokens.txt,MODEL_CARD.md} "$OUT/assets/models/tts-april/"
  cp models/tts-sova/{piper_enc.onnx,piper_dec.onnx,tokens.txt,MODEL_CARD.md} "$OUT/assets/models/tts-sova/"
fi
# Распознавание (в git не лежит — scripts/fetch_asr_model.sh); без него команды будут без текста.
if [ -f models/asr/encoder.onnx ]; then
  mkdir -p "$OUT/assets/models/asr"
  cp models/asr/{encoder.onnx,decoder.onnx,joiner.onnx,tokens.txt} "$OUT/assets/models/asr/"
else
  echo "ВНИМАНИЕ: нет models/asr — запустите scripts/fetch_asr_model.sh" >&2
fi

if [ -n "${JARVIS_GIGAAM_MODELS:-}" ]; then
  mkdir -p "$OUT/assets/models/gigaam"
  cp "$JARVIS_GIGAAM_MODELS"/{pre.onnx,v4_ctc.int8.onnx,v4_ctc_e2e_vocab.txt,LICENSE.txt,PREPROCESSOR_LICENSE.txt} "$OUT/assets/models/gigaam/"
fi

echo "ядро: $OUT/jniLibs/arm64-v8a/libjarvis_ffi.so ($(du -h "$OUT/jniLibs/arm64-v8a/libjarvis_ffi.so" | cut -f1))"
