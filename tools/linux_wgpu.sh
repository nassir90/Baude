#!/bin/sh
# wgpu-native for Linux x86-64: what Blood's `ui` draws with there. Fetched once from its makers' release, and never used unless it's this very file.
#   sh tools/linux_wgpu.sh FOLDER        (a new one: the archive's put there and unpacked: include/webgpu, lib)
# WGPU_ZIP=PATH: from a copy that's here already, checked all the same.
set -eu
TAG=v29.0.1.1
URL=https://github.com/gfx-rs/wgpu-native/releases/download/$TAG/wgpu-linux-x86_64-release.zip
SUM=95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a
TO=$1
[ ! -e "$TO" ] || { echo "$TO is there already" >&2; exit 1; }
mkdir -p "$TO"
cd "$TO"
if [ -n "${WGPU_ZIP:-}" ]; then cp "$WGPU_ZIP" wgpu.zip; else curl -fsSL --proto '=https' --max-time 600 -A curl -o wgpu.zip "$URL"; fi
echo "$SUM  wgpu.zip" | sha256sum -c - >&2 || { rm wgpu.zip; exit 1; }
# (nothing in it may land outside the folder)
python3 -I - wgpu.zip <<'P'
import stat, sys, zipfile
for x in zipfile.ZipFile(sys.argv[1]).infolist():
    if x.filename.startswith("/") or ".." in x.filename.split("/") or stat.S_ISLNK(x.external_attr >> 16): sys.exit("refused: " + x.filename)
    print(x.file_size, x.filename)
P
[ "${LIST:-}" = 1 ] || python3 -I -c 'import sys, zipfile; zipfile.ZipFile("wgpu.zip").extractall(".")'
