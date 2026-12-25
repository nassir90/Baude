#!/bin/bash
# Keep optional speech assets outside the application bundle.
set -euo pipefail
dir=${BAUDE_VOICE_DIR:-"$HOME/.cache/baude-voice"}
mkdir -p "$dir"
cd "$dir"
# (Linux often has no shasum on its path, macOS no sha256sum before 15)
sums() { if command -v shasum >/dev/null; then shasum -a 256 -c -; else sha256sum -c -; fi; }
fetch() {
  local asset=$1 hash=$2 url=$3
  if ! echo "$hash  $asset" | sums >/dev/null 2>&1; then
    curl -fsSL --retry 3 "$url" -o "$asset.part"
    echo "$hash  $asset.part" | sums
    mv "$asset.part" "$asset"
  fi
}
release=https://github.com/k2-fsa/sherpa-onnx/releases/download
fetch silero_vad.onnx 9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6 "$release/asr-models/silero_vad.onnx"
# Optional offline inputs are independent of Pocket TTS and streaming captions.
case "${1:-}" in
  --parakeet-v2|--parakeet-v3)
    model=sherpa-onnx-nemo-parakeet-tdt-0.6b-${1##*-}-int8
    hash=a2bc508667e1016024d4a335627c1f3d866a0b9e70a2279fed299b18e756e3d1
    if [[ $1 == --parakeet-v2 ]]; then
      hash=6fc4426b54aa549a0019b8a75b8dea59164e71790a37ac56a045ad57f915f714
    fi
    fetch "$model.tar.bz2" "$hash" "$release/asr-models/$model.tar.bz2"
    tar -xjf "$model.tar.bz2"
    exit
    ;;
esac
install_mlx() {
  command -v uv >/dev/null || { echo "Install uv first with brew install uv" >&2; exit 1; }
  uv venv --allow-existing --python 3.12 mlx
  uv pip install --python mlx/bin/python 'mlx-audio[server]==0.6.10'
  export HF_HUB_DISABLE_XET=1
}
if [[ ${1:-} == --parakeet-mlx ]]; then
  install_mlx
  mlx/bin/hf download mlx-community/parakeet-tdt-0.6b-v3
  exit
fi
live=sherpa-onnx-nemo-streaming-fast-conformer-transducer-en-480ms-int8
fetch "$live.tar.bz2" da93061cbf7b708b6b65976f70b29f519be29df750d8cdcabf98c65645930f13 "$release/asr-models/$live.tar.bz2"
if [[ ! -f $live/.ready || -n ${BAUDE_VOICE_REPAIR:-} ]]; then
  tar -xjf "$live.tar.bz2"
  touch "$live/.ready"
fi
if [[ ${1:-} == --mlx ]]; then
  install_mlx
  mlx/bin/hf download mlx-community/pocket-tts-8bit
  mlx/bin/hf download mlx-community/whisper-base.en-asr-8bit
  mlx/bin/hf download kyutai/pocket-tts-without-voice-cloning --include 'embeddings/*.safetensors' --revision d4fdd22ae8c8e1cb3634e150ebeff1dab2d16df3
  exit
fi
tts=sherpa-onnx-pocket-tts-int8-2026-01-26
asr=sherpa-onnx-whisper-base.en
fetch "$tts.tar.bz2" f4da7c7bd465f7b91e89191487fe90504396a51d6f0bcf94d0787633e2657293 "$release/tts-models/$tts.tar.bz2"
fetch "$asr.tar.bz2" 475bc7052ce299c007f6d5d5407ba8601f819a2867f6eecee510ed17df581542 "$release/asr-models/$asr.tar.bz2"
fetch alba.wav 46264e83cb99115c3d210260e029117566d9c64f20266d10daa78107759ede3e https://huggingface.co/kyutai/tts-voices/resolve/main/alba-mackenna/casual.wav
for model in "$tts" "$asr"; do
  if [[ ! -f $model/.ready || -n ${BAUDE_VOICE_REPAIR:-} ]]; then
    tar -xjf "$model.tar.bz2"
    touch "$model/.ready"
  fi
done
fetch marius.wav 076968c3122520f3412eb7090e8c1c3f75fe57be1e24a2f96465583d84c71e16 https://huggingface.co/kyutai/tts-voices/resolve/main/voice-donations/Selfie.wav
fetch anna.wav 0a6de25cf12bf1540beb85979f306a92be81fecc051c547c5395e7e5237a3856 https://huggingface.co/kyutai/tts-voices/resolve/main/vctk/p228_023_enhanced.wav
fetch fantine.wav 5f07d4e2a3f20a15572aae885156b43ef3fc12ef3812996fd135680d9956448b https://huggingface.co/kyutai/tts-voices/resolve/main/vctk/p244_023_enhanced.wav
fetch javert.wav b889e080eec3efa824bddaf875b4f531d75464f88128d08941ae648d9d3ade70 https://huggingface.co/kyutai/tts-voices/resolve/main/voice-donations/Butter.wav
fetch cosette.wav 7f8a92c1b60040f93d82093099a456f0fa997c715065078800a8e95db60bea77 https://huggingface.co/kyutai/tts-voices/resolve/main/expresso/ex04-ex02_confused_001_channel1_499s.wav
fetch jean.wav a5a00cb7dd838006bb43f6a9d0c505e79be7ddca9ef1e472d80191d22cb8a784 https://huggingface.co/kyutai/tts-voices/resolve/main/ears/p010/freeform_speech_01_enhanced.wav
fetch eponine.wav a13c27fb47627b05223691a0ef2974358a18c886e6c2f9d2762ff1d02c20926b https://huggingface.co/kyutai/tts-voices/resolve/main/vctk/p262_023_enhanced.wav
fetch azelma.wav 60e3d26cdf2efdec5df712152c839928f4d5522821e6554ae11fd96c57ab1026 https://huggingface.co/kyutai/tts-voices/resolve/main/vctk/p303_023_enhanced.wav
