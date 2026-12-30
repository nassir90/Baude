#!/bin/sh
# Gets the Blood compiler this is built with, and its library's source, into .toolchain (BLOOD_DIR names another folder):
# release 0.0.26 of github.com/anomalyco/blood, refused unless it's the very file named here.
set -eu
cd "$(dirname "$0")/.."
V=0.0.26 COMMIT=5e39bf1df33b6f948a10ad29dc8060682bf0233d FROM=https://github.com/anomalyco/blood
TO=${BLOOD_DIR:-$PWD/.toolchain}
case "$(uname) $(uname -m)" in
  "Darwin arm64")  F=macos-arm64  SUM=d057a989731a975d68da322a5cee546b72dff5a0553ae9a7df0bf3cdbe2bf028 ;;
  "Linux x86_64")  F=linux-x86_64 SUM=48d8559540831112ae35d5699db990eec5176566eee8e3ac29505fd34e62c1e6 ;;
  "Linux aarch64") F=linux-arm64  SUM=5dfb7513c951b806aa32caf6c2bfedefd07e509571634624f5f27062ad219870 ;;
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
[ "$(cat "$TO/toolchain/share/skill/.version" 2>/dev/null)" = "$V" ] || {
  echo "stale toolchain in $TO, use an empty BLOOD_DIR for Blood $V" >&2; exit 1;
}
[ -d "$TO/src" ] || { git clone -q --depth=1 -c advice.detachedHead=false --branch "v$V" "$FROM.git" "$TO/src.new"; mv "$TO/src.new" "$TO/src"; }
[ "$(git -C "$TO/src" rev-parse HEAD)" = "$COMMIT" ] || { echo "$TO/src isn't Blood $V's source ($COMMIT)" >&2; exit 1; }
./sandboxed-blood pkg fetch
