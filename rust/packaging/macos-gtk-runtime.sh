#!/usr/bin/env bash
# Puts Homebrew's GTK into a .app so it runs on a Mac without Homebrew: the dylibs it links in Contents/Frameworks
# (dylibbundler rewrites the load paths), GSettings schemas and icon themes in Contents/Resources/share, which the
# app points GTK at when it starts (frontend-gtk's main.rs). The rewritten files are signed ad hoc so arm64 loads them.
# Usage: macos-gtk-runtime.sh "Baude GTK.app"
set -euo pipefail
bundle=$1
brew=$(brew --prefix)
exe=$(find "$bundle/Contents/MacOS" -type f -perm -u+x | head -1)
frameworks="$bundle/Contents/Frameworks" share="$bundle/Contents/Resources/share"
dylibbundler -of -cd -b -x "$exe" -d "$frameworks" -p @executable_path/../Frameworks/ -s "$brew/lib" </dev/null
mkdir -p "$share/glib-2.0/schemas" "$share/icons"
cp "$brew/share/glib-2.0/schemas/gschemas.compiled" "$share/glib-2.0/schemas/"
for theme in Adwaita hicolor; do
  [ -d "$brew/share/icons/$theme" ] && cp -R "$brew/share/icons/$theme" "$share/icons/"
done
codesign --force -s - "$frameworks"/*.dylib "$exe"
codesign --force -s - "$bundle"
if otool -L "$exe" "$frameworks"/*.dylib | grep -E "^\s+$brew/"; then
  echo "a library still loads from Homebrew" >&2; exit 1
fi
