#!/bin/sh
# Builds baude-speech, with sherpa-onnx 2.0.4's own library, unpacked into .toolchain (nothing's fetched):
# SHERPA_ONNX_LIB_DIR names another folder of it. Without one there's no program, and the app says so when it's asked to listen.
set -eu
cd "$(dirname "$0")"
LIB=${SHERPA_ONNX_LIB_DIR:-$PWD/../../.toolchain/sherpa-onnx-v2.0.4-osx-arm64-static-lib/lib}
OUT=${1:-../baude-speech}
# The library that was looked through (views/voice/README.md): another isn't linked.
if [ ! -f "$LIB/libsherpa-onnx-c-api.a" ]; then echo "no sherpa-onnx in $LIB: no baude-speech" >&2; exit 0; fi
WANT=$(cat library.sha256)
HAS=$(cd "$LIB" && cat libsherpa-onnx-c-api.a libsherpa-onnx-core.a libonnxruntime.a | shasum -a 256 | cut -d' ' -f1)
if [ "$HAS" != "$WANT" ]; then echo "the library in $LIB isn't the one that was looked through" >&2; exit 1; fi
set --
for l in sherpa-onnx-c-api sherpa-onnx-core kaldi-hmm-gmm-core kaldi-native-io-core kaldi-decoder-core sherpa-onnx-kaldifst-core sherpa-onnx-fstfar sherpa-onnx-fstlookahead \
         sherpa-onnx-fstngram sherpa-onnx-fst kaldi-native-fbank-core kissfft-float onnxruntime ssentencepiece_core utf8proc; do set -- "$@" "$LIB/lib$l.a"; done
clang -O2 -Wall -Wextra -fobjc-arc -mmacosx-version-min=14.0 speech.m "$@" -lc++ -framework Foundation -Wl,-dead_strip -o "$OUT.new"
strip -x "$OUT.new" 2>/dev/null
codesign --force --sign - "$OUT.new" 2>/dev/null
mv "$OUT.new" "$OUT"
