#!/usr/bin/env bash
# tests/rust_shots.py headless: Xvfb, a temp HOME, GL in software for the Python app, Vulkan for the Rust one.
set -euo pipefail
cd "$(dirname "$0")/.."
home=$(mktemp -d /tmp/baude-shots-home.XXXXXX)
trap 'rm -rf "$home"' EXIT
exec env -u WAYLAND_DISPLAY HOME="$home" GDK_BACKEND=x11 GSK_RENDERER="${GSK_RENDERER:-gl}" LIBGL_ALWAYS_SOFTWARE=1 \
    BAUDE_SSH=false VK_ICD_FILENAMES="${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/lvp_icd.json}" xvfb-run --auto-servernum --server-args="-screen 0 1920x1000x24" \
    python3 tests/rust_shots.py "$@"
