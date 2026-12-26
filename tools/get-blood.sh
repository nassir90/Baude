#!/bin/sh
# Gets the Blood compiler this is built with, and its library's source, into .toolchain (BLOOD_DIR names another folder):
# release 0.0.22 of github.com/anomalyco/blood, refused unless it's the very file named here.
set -eu
cd "$(dirname "$0")/.."
V=0.0.22 COMMIT=0d07ddcf89721ce27cff19f8a346029fc0f28937 FROM=https://github.com/anomalyco/blood
TO=${BLOOD_DIR:-$PWD/.toolchain}
case "$(uname) $(uname -m)" in
  "Darwin arm64")  F=macos-arm64  SUM=c25990eff1787df0a1be04a66173f5f46c32d0c9c90766ec3b28a70d6f17d5c4 ;;
  "Linux x86_64")  F=linux-x86_64 SUM=f2189452575967f00d754e8a9c67dc6a915f9d8e8110b65514dcf52547e20b7b ;;
  "Linux aarch64") F=linux-arm64  SUM=2a40114ff137097ea3910351f8859762712af567d5d4387ccf92ed15071da468 ;;
  *) echo "Blood $V has no compiler for $(uname) $(uname -m)" >&2; exit 1 ;;
esac
mkdir -p "$TO"
if [ ! -x "$TO/toolchain/blood" ]; then
  curl -fL --proto '=https' -o "$TO/blood.tar.gz" "$FROM/releases/download/v$V/blood-$V-$F.tar.gz"
  HAS=$( (sha256sum "$TO/blood.tar.gz" 2>/dev/null || shasum -a 256 "$TO/blood.tar.gz") | cut -d' ' -f1)
  [ "$HAS" = "$SUM" ] || { rm "$TO/blood.tar.gz"; echo "that isn't Blood $V: its sha256 is $HAS" >&2; exit 1; }
  rm -rf "$TO/toolchain.new"; mkdir "$TO/toolchain.new"
  tar -xzf "$TO/blood.tar.gz" -C "$TO/toolchain.new"
  mv "$TO/toolchain.new" "$TO/toolchain"; rm "$TO/blood.tar.gz"
fi
# (all of its history: from a shallow clone 0.0.22's `pkg fetch` starts gits without end)
[ -d "$TO/src" ] || { git clone -q -c advice.detachedHead=false --branch "v$V" "$FROM.git" "$TO/src.new"; mv "$TO/src.new" "$TO/src"; }
[ "$(git -C "$TO/src" rev-parse HEAD)" = "$COMMIT" ] || { echo "$TO/src isn't Blood $V's source ($COMMIT)" >&2; exit 1; }
./sandboxed-blood pkg fetch
