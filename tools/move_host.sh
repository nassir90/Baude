#!/bin/sh
# This machine's Baude host moved from the Rust one to ours, or back: tools/move_host.py says how. Copy both beside `baude-daemon` and its `themes`.
exec "$(command -v python3 || echo /usr/bin/python3)" -I "$(cd "$(dirname "$0")" && pwd -P)/move_host.py" "$@"
