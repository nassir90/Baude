#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
case $(uname -sm) in
  'Darwin arm64') target=aarch64-apple-darwin ;;
  'Linux x86_64') target=x86_64-unknown-linux-gnu ;;
  *) exit 1 ;;
esac
root=out/host-blood
mkdir -p "$root/bin"
exe=$root/bin/baude-daemon
if [ "$#" = 0 ]; then ./sandboxed-blood build daemon --release -o "$exe"; else cp "$1" "$exe"; fi
case $target in
  *darwin) strip -x "$exe"; codesign --force --sign - "$exe"; codesign --verify --strict "$exe" ;;
  *) strip --strip-all "$exe" ;;
esac
"$exe" --version
python3 -I - "$target" "$root/release.json" <<'PY'
import os, json, sys
e = os.environ
with open(sys.argv[2], "w") as f:
    json.dump(dict(app="host-blood", target=sys.argv[1], code=int(e["BAUDE_CODE"]), release=e["BAUDE_RELEASE"],
                   commit=e["BAUDE_COMMIT"], made=int(e["BAUDE_MADE"]), checkout=""), f)
PY
COPYFILE_DISABLE=1 tar -C out -czf out/host-blood.tar.gz host-blood/bin/baude-daemon host-blood/release.json
