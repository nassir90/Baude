#!/bin/sh
# Packs the Linux apps: out/baude-blood-linux-x86_64.tar.gz, one folder that runs from wherever it's unpacked. bin/baude-blood is all three apps, by the name
# it's started by (desktop/linux/core.c, is_app); `bin/baude-blood --install` puts them among the person's applications.
#   sh desktop/linux/bundle.sh PROGRAM      PROGRAM: a build of desktop for Linux, with what it draws with inside it (tools/linux_wgpu.sh)
# BAUDE_RELEASE=1.2.0 makes one to give out. What it's from is git's to say; a copy without git is told: BAUDE_COMMIT, BAUDE_MADE, BAUDE_COUNT.
set -eu
cd "$(dirname "$0")/../.."
PROGRAM=$1 NAME=baude-blood-linux-x86_64
IN=out/linux ROOT=out/linux/$NAME
rm -rf "$IN"
mkdir -p "$ROOT/bin" "$ROOT/share/baude-blood"
S=$ROOT/share/baude-blood
cp "$PROGRAM" "$ROOT/bin/baude-blood"
strip --strip-all "$ROOT/bin/baude-blood"
for app in record multiplex; do ln -s baude-blood "$ROOT/bin/$app-blood"; done
cp -R desktop/linux/licences "$S/licences"
cp -R desktop/fonts "$S/fonts"
cp -R desktop/logos "$S/logos"
for app in record multiplex; do cp "apps/$app/icon.png" "$S/$app.png"; done
cp look/icons.ttf desktop/icon.png "$S/"
COMMIT=${BAUDE_COMMIT:-$(git rev-parse HEAD 2>/dev/null || true)}
MADE=${BAUDE_MADE:-$(git log -1 --format=%ct 2>/dev/null || true)}
COUNT=${BAUDE_COUNT:-$(git rev-list --count HEAD 2>/dev/null || true)}
# (its commits go with it, for ☰ → Changelog where no checkout can be asked: sha, when, its parents, what it says; client/history.blood reads them)
if [ -n "${BAUDE_COMMITS:-}" ]; then
    cp "$BAUDE_COMMITS" "$S/commits"
elif [ -n "$COMMIT" ]; then
    git log --format='%h%x1f%ct%x1f%p%x1f%s' "$COMMIT" > "$S/commits" 2>/dev/null || rm -f "$S/commits"
fi
RELEASE=${BAUDE_RELEASE:-}
FROM=$PWD; [ -z "$RELEASE" ] || FROM=
[ -z "$COMMIT" ] || printf '%s %s\n%s\n' "$COMMIT" "$MADE" "$COUNT" > "$S/build"
python3 -I - "$ROOT/release.json" "$RELEASE" "$COMMIT" "${MADE:-0}" "$FROM" "${BAUDE_CODE:-$(date +%Y%m%d%H%M)}" <<'P'
import json, sys
to, release, commit, made, checkout, code = sys.argv[1:]
json.dump({"app": "baude-blood", "target": "x86_64-unknown-linux-gnu", "code": int(code), "release": release, "commit": commit, "made": int(made), "checkout": checkout}, open(to, "w"))
P
cat > "$ROOT/README.md" <<'R'
# Baude Blood

`bin/baude-blood` starts it from here. `bin/baude-blood --install` adds it to your applications; `--uninstall` takes it out.
R
chmod -R u+w,go-w "$ROOT"
tar --owner=0 --group=0 --sort=name -C "$IN" -czf "out/$NAME.tar.gz" "$NAME"
sha256sum "out/$NAME.tar.gz"
echo "unpacked $(du -sh "$ROOT" | cut -f1), packed $(du -h "out/$NAME.tar.gz" | cut -f1)"
