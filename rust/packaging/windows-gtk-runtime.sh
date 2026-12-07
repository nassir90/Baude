#!/usr/bin/env bash
# Copies the GTK runtime from gvsbuild ($GTK_DIR) beside a staged bin\frontend-gtk.exe, in the layout GTK looks for
# on Windows (data in ..\share and ..\lib from the DLLs): every DLL, GSettings schemas, icon themes, pixbuf loaders.
# Usage: windows-gtk-runtime.sh <stage dir>
set -euo pipefail
stage=$1
gtk=$(cygpath -u "$GTK_DIR")
cp "$gtk"/bin/*.dll "$stage/bin/"
mkdir -p "$stage/share/glib-2.0/schemas" "$stage/share/icons" "$stage/lib"
cp "$gtk/share/glib-2.0/schemas/gschemas.compiled" "$stage/share/glib-2.0/schemas/"
for theme in Adwaita hicolor; do
  [ -d "$gtk/share/icons/$theme" ] && cp -R "$gtk/share/icons/$theme" "$stage/share/icons/"
done
[ -d "$gtk/lib/gdk-pixbuf-2.0" ] && cp -R "$gtk/lib/gdk-pixbuf-2.0" "$stage/lib/"
true
