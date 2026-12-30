#!/bin/sh
# Puts "Hey Meta"'s files where android/build.sh takes them (BAUDE_WAKE, else ~/.cache/baude-voice/android-wake), from sherpa-onnx's
# releases on GitHub, each archive checked against the hash of the one that was looked through (hf-wake.md): nothing in them is run.
#   sherpa-onnx 2.0.4's Android library, onnxruntime linked in (Apache-2.0): arm64 libsherpa-onnx-jni.so, 26.5 MB
#   the keyword model sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01 (Apache-2.0): 6 MB of it
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
TO=${BAUDE_WAKE:-$HOME/.cache/baude-voice/android-wake}
AT=https://github.com/k2-fsa/sherpa-onnx/releases/download
LIB=sherpa-onnx-v2.0.4-android-static-link-onnxruntime.tar.bz2; LIB_SUM=f2959b88ede92654116c19da10b0acc25022bbe399c289c257e080be3b15d77b
KWS=sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01; KWS_SUM=f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
curl -fsSL -o "$work/lib.tar.bz2" "$AT/v2.0.4/$LIB"
curl -fsSL -o "$work/kws.tar.bz2" "$AT/kws-models/$KWS.tar.bz2"
echo "$LIB_SUM  $work/lib.tar.bz2" | shasum -a 256 -c -
echo "$KWS_SUM  $work/kws.tar.bz2" | shasum -a 256 -c -
mkdir -p "$TO" "$work/x"
tar -xjf "$work/lib.tar.bz2" -C "$work/x" ./jniLibs/arm64-v8a/libsherpa-onnx-jni.so
tar -xjf "$work/kws.tar.bz2" -C "$work/x"
cp "$work/x/jniLibs/arm64-v8a/libsherpa-onnx-jni.so" "$TO/"
m="$work/x/$KWS"
cp "$m/encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx" "$TO/encoder.int8.onnx"
cp "$m/decoder-epoch-12-avg-2-chunk-16-left-64.onnx" "$TO/decoder.onnx"
cp "$m/joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx" "$TO/joiner.int8.onnx"
cp "$m/tokens.txt" "$TO/"
(cd "$TO" && shasum -a 256 -c "$HERE/wake.sha256")
