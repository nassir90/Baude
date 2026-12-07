#!/usr/bin/env bash
# tests/side_panel_shots.py headless: Xvfb, a temp HOME, GL in software for the Python and gtk-rs apps, lavapipe Vulkan
# for GPUI. Args pass through (--out DIR --gtk BIN --gpui BIN --theme PKG -k NAME).
set -euo pipefail
cd "$(dirname "$0")/.."
home=$(mktemp -d /tmp/baude-side-shots.XXXXXX)
trap 'rm -rf "$home"' EXIT
exec env -u WAYLAND_DISPLAY HOME="$home" GDK_BACKEND=x11 GSK_RENDERER="${GSK_RENDERER:-ngl}" LIBGL_ALWAYS_SOFTWARE=1 \
    BAUDE_SSH=false GSETTINGS_BACKEND=memory NO_AT_BRIDGE=1 \
    VK_ICD_FILENAMES="${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/lvp_icd.json}" \
    xvfb-run --auto-servernum --server-args="-screen 0 1920x1000x24" python3 tests/side_panel_shots.py "$@"
