#!/usr/bin/env bash
# Regenerate the screenshot matrix (every screen, light and dark) headless in Xvfb.
# Args pass through to screenshots.py (-k NAME, --out DIR). Output: screenshots/index.html
# --themes first: tests/theme_sheet.py instead (the important scenes under every theme). Output: theme-sheet/index.html
set -euo pipefail
cd "$(dirname "$0")/.."

script=tests/screenshots.py
if [ "${1:-}" = --themes ]; then
    script=tests/theme_sheet.py
    shift
fi

if ! command -v xvfb-run >/dev/null; then
    echo "xvfb-run not found (Debian/Ubuntu: sudo apt install xvfb)" >&2
    exit 1
fi

# X11 + cairo for the virtual display (no GPU), unless GSK_RENDERER says otherwise (gl, with LIBGL_ALWAYS_SOFTWARE=1:
# a theme's textures kept in their boxes); a screen wide enough for the widest scene.
exec env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER="${GSK_RENDERER:-cairo}" \
    xvfb-run --auto-servernum --server-args="-screen 0 1920x1000x24" \
    python3 "$script" "$@"
