#!/usr/bin/env bash
# Packages one built binary of the Rust suite (cargo build --release) into rust/dist/ for its OS:
#   macOS: a .app zipped with ditto (GTK's libraries and data inside for gtk-rs); the daemon as a tarball
#   Linux: a tarball
#   Windows: a zip with bin\ (and GTK's DLLs, share\ and lib\ for gtk-rs)
# Usage: package.sh daemon|gtk|gpui <target triple> <version>
set -euo pipefail
app=$1 target=$2 version=$3
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/.."
case $app in
  daemon) crate=baude-daemon product="" ;;
  gtk) crate=frontend-gtk product="Baude GTK" ;;
  gpui) crate=frontend-gpui product="Baude GPUI" ;;
  *) echo "unknown app $app" >&2; exit 2 ;;
esac
stem="baude-$app-$version-$target"
# (the companion apps built beside a desktop: put beside its binary, where Baude and the daemon look for them)
companions=()
for c in emission multiplex record; do
  [ "$app" = daemon ] && [ "$c" = record ] && continue
  # (each built for this app's frontend, named for it: emission-gtk beside Baude GTK, emission-gpui beside Baude GPUI)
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
      if [ "$app" = gpui ] || [ "$app" = gtk ]; then
        plutil -replace NSMicrophoneUsageDescription -string "Talk to the assistant in the selected Baude chat." "$bundle/Contents/Info.plist"
      fi
      [ "$app" = gtk ] && "$here/macos-gtk-runtime.sh" "$bundle"
      # (GTK's icons beside its program, where it looks for them (app::icons_folder): not the CI checkout's path it
      # was built with)
      [ "$app" = gtk ] && cp -R ../schema/icons "$bundle/Contents/MacOS/icons"
      for c in ${companions[@]+"${companions[@]}"}; do cp "$c" "$bundle/Contents/MacOS/"; done
      ditto -c -k --keepParent "$bundle" "$dist/$stem.zip"
    fi ;;
  *-linux-*)
    cp "target/release/$crate" "$stage/"
    for c in ${companions[@]+"${companions[@]}"}; do cp "$c" "$stage/"; done
    [ "$app" = daemon ] && cp target/release/pi-claude "$stage/"
    [ "$app" = gtk ] && cp -R ../schema/icons "$stage/icons"
    # Strip DWARF debug info on Linux so daemon tarballs stay under Cloudflare's 25 MiB asset limit.
    if [ "$app" = daemon ] && command -v strip >/dev/null 2>&1; then
      strip --strip-debug "$stage/$crate" "$stage/pi-claude"
    fi
    tar -C "$(dirname "$stage")" -czf "$dist/$stem.tar.gz" "$stem" ;;
  *-windows-*)
    mkdir -p "$stage/bin"
    cp "target/release/$crate.exe" "$stage/bin/"
    # (Record, Emission and Multiplex beside it in bin\, as on macOS and Linux: where Baude and the daemon look)
    for c in ${companions[@]+"${companions[@]}"}; do cp "$c" "$stage/bin/"; done
    [ "$app" = gtk ] && "$here/windows-gtk-runtime.sh" "$stage"
    [ "$app" = gtk ] && cp -R ../schema/icons "$stage/bin/icons"
    (cd "$(dirname "$stage")" && 7z a -tzip -bd "$dist/$stem.zip" "$stem" >/dev/null) ;;
esac
ls -l "$dist"
