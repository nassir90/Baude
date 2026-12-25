#!/usr/bin/env bash
# Packages one built binary of the Rust suite (cargo build --release) into rust/dist/ for its OS:
#   macOS: a .app zipped with ditto; the daemon as a tarball
#   Linux: a tarball
#   Windows: a zip with bin\
# Usage: package.sh daemon|gpui <target triple> <version>
set -euo pipefail
app=$1 target=$2 version=$3
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/.."
case $app in
  daemon) crate=baude-daemon product="" ;;
  gpui) crate=frontend-gpui product="Baude GPUI" ;;
  *) echo "unknown app $app" >&2; exit 2 ;;
esac
stem="baude-$app-$version-$target"
# (the companion apps built beside a desktop: put beside its binary, where Baude and the daemon look for them)
companions=()
for c in emission multiplex record; do
  [ "$app" = daemon ] && [ "$c" = record ] && continue
  # (each named for its frontend, GPUI: emission-gpui beside Baude GPUI)
  # (Windows' with .exe: a companion that's built is never left out of its package)
  for name in "$c-$app" "$c" "$c-$app.exe" "$c.exe"; do
    [ -f "target/release/$name" ] && { companions+=("target/release/$name"); break; }
  done
done
dist=$PWD/dist stage=$PWD/target/stage/$stem
rm -rf "$stage" && mkdir -p "$dist" "$stage"

case $target in
  *-apple-darwin)
    if [ -z "$product" ]; then
      cp "target/release/$crate" "$stage/"
      for c in ${companions[@]+"${companions[@]}"}; do cp "$c" "$stage/"; done
      cp target/release/pi-claude "$stage/"  # (local models' chats, beside the daemon: models::pi_exe)
      tar -C "$(dirname "$stage")" -czf "$dist/$stem.tar.gz" "$stem"
    else
      cargo packager -p "$crate" --release --formats app --out-dir "$stage"
      bundle="$stage/$product.app"
      if [ "$app" = gpui ]; then
        plutil -replace NSMicrophoneUsageDescription -string "Talk to the assistant in the selected Baude chat." "$bundle/Contents/Info.plist"
      fi
      for c in ${companions[@]+"${companions[@]}"}; do cp "$c" "$bundle/Contents/MacOS/"; done
      ditto -c -k --keepParent "$bundle" "$dist/$stem.zip"
    fi ;;
  *-linux-*)
    cp "target/release/$crate" "$stage/"
    for c in ${companions[@]+"${companions[@]}"}; do cp "$c" "$stage/"; done
    [ "$app" = daemon ] && cp target/release/pi-claude "$stage/"
    # (no line tables in a package: the daemon profiles itself by function name, which --strip-debug keeps: ownwatch.rs)
    if [ "$app" = daemon ] && command -v strip >/dev/null 2>&1; then
      strip --strip-debug "$stage/$crate" "$stage/pi-claude"
    fi
    # (starts on Ubuntu 22.04 and Debian 12, as README.md says: nothing in it needs a newer glibc than 22.04's)
    needs=$(for f in "$stage"/*; do objdump -T "$f" || exit 1; done | { grep -oE 'GLIBC_[0-9.]+' || true; } | sort -Vu | tail -1)
    echo "Needs ${needs:-no glibc}"
    if [ "$(printf '%s\n' "$needs" GLIBC_2.35 | sort -V | tail -1)" != GLIBC_2.35 ]; then
      echo "$stem needs $needs: Linux packages are built in Ubuntu 22.04 (rust-release.yml)" >&2
      exit 1
    fi
    tar -C "$(dirname "$stage")" -czf "$dist/$stem.tar.gz" "$stem" ;;
  *-windows-*)
    mkdir -p "$stage/bin"
    cp "target/release/$crate.exe" "$stage/bin/"
    # (the daemon's functions' names, which on macOS and Linux are in the program: by the name it looks for them)
    [ "$app" = daemon ] && cp target/names.pdb "$stage/bin/${crate//-/_}.pdb"
    # (Record, Emission and Multiplex beside it in bin\, as on macOS and Linux: where Baude and the daemon look)
    for c in ${companions[@]+"${companions[@]}"}; do cp "$c" "$stage/bin/"; done
    (cd "$(dirname "$stage")" && 7z a -tzip -bd "$dist/$stem.zip" "$stem" >/dev/null) ;;
esac
ls -l "$dist"
