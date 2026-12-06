#!/bin/bash
# Phase 2, as the distro's user: claude, Baude's checkout, and the mapping of Windows folders, links and
# notifications into the Linux side.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/config.env"
export PATH="$HOME/.local/bin:$PATH"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
export DBUS_SESSION_BUS_ADDRESS="${DBUS_SESSION_BUS_ADDRESS:-unix:path=$XDG_RUNTIME_DIR/bus}"

lin() { wslpath -u "$1"; }
WH=$(lin "$WIN_HOME")

# ---- the claude CLI (Linux build, its own sign-in)
if [ ! -x "$HOME/.local/bin/claude" ]; then
  curl -fsSL https://claude.ai/install.sh | bash
fi

# ---- Baude's checkout, on the distro's own disk (fast, Unix line endings); it updates itself from REPO_URL
if [ ! -d "$HOME/Baude/.git" ]; then
  src=""
  [ -n "${REPO_WIN:-}" ] && src=$(lin "$REPO_WIN")
  if [ -n "$src" ] && [ -d "$src/.git" ]; then
    git config --global --add safe.directory "$src"
    git config --global --add safe.directory "$src/.git"
    git clone --depth 1 "file://$src" "$HOME/Baude" || rm -rf "$HOME/Baude"
    git config --global --unset-all safe.directory || true
  fi
  [ -d "$HOME/Baude/.git" ] || git clone --depth 1 "$REPO_URL" "$HOME/Baude"
  git -C "$HOME/Baude" remote set-url origin "$REPO_URL"
fi

# ---- Baude's commands in ~/.local/bin, its .desktop entries and logos
python3 "$HOME/Baude/baude.py" --install

# ---- Windows folders in the Linux home: ~/Desktop, ~/Documents ... are the Windows ones
link() {
  local name=$1 target
  target=$(lin "$2") || return 0
  [ -d "$target" ] || return 0
  if [ -e "$HOME/$name" ] && [ ! -L "$HOME/$name" ]; then
    rmdir "$HOME/$name" 2>/dev/null || return 0   # (something's in it: left alone)
  fi
  ln -sfn "$target" "$HOME/$name"
}
link Windows "$WIN_HOME"
link Desktop "$WIN_DESKTOP"
link Documents "$WIN_DOCUMENTS"
link Downloads "$WIN_DOWNLOADS"
link Pictures "$WIN_PICTURES"

mkdir -p "$HOME/.config/gtk-3.0" "$HOME/.config/gtk-4.0"
cat > "$HOME/.config/user-dirs.dirs" <<'EOF'
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOCUMENTS_DIR="$HOME/Documents"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_PICTURES_DIR="$HOME/Pictures"
EOF

# File choosers: the Windows home and every Windows drive in the sidebar
python3 - "$WH" > "$HOME/.config/gtk-3.0/bookmarks" <<'EOF'
import os, sys, urllib.parse
print("file://" + urllib.parse.quote(sys.argv[1]) + " Windows Home")
for d in sorted(os.listdir("/mnt")):
    if len(d) == 1 and os.path.isdir("/mnt/" + d):
        print(f"file:///mnt/{d} {d.upper()}: drive")
EOF

# ---- anything "opened" goes to its Windows default app
apps="$HOME/.local/share/applications"
mkdir -p "$apps"
types="x-scheme-handler/http;x-scheme-handler/https;x-scheme-handler/mailto;inode/directory;application/octet-stream;text/plain;text/html;text/markdown;application/pdf;image/png;image/jpeg;image/gif;image/webp;image/svg+xml;video/mp4;application/json;application/zip;"
cat > "$apps/baude-winopen.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Open in Windows
Exec=/usr/local/bin/baude-winopen %u
NoDisplay=true
MimeType=$types
EOF
{
  echo "[Default Applications]"
  for t in ${types//;/ }; do echo "$t=baude-winopen.desktop"; done
} > "$HOME/.config/mimeapps.list"
update-desktop-database "$apps" 2>/dev/null || true

# ---- notifications become Windows toasts
mkdir -p "$HOME/.local/share/dbus-1/services"
cat > "$HOME/.local/share/dbus-1/services/org.freedesktop.Notifications.service" <<'EOF'
[D-BUS Service]
Name=org.freedesktop.Notifications
Exec=/usr/local/bin/baude-notifyd
EOF

# ---- logos as .ico and the list of apps, for the Windows shortcuts
python3 "$HERE/files/mkico.py" "$HERE/icons"

echo "user phase done"
