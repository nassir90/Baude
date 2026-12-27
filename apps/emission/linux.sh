#!/bin/sh
# The agent runs without a desktop. Keep the driver beside the executable.
set -eu
cd "$(dirname "$0")/../.."
mkdir -p out
./sandboxed-blood build apps/emission --release -o out/emission-blood-agent
install -m 644 apps/emission/native/chromium.py out/chromium.py
