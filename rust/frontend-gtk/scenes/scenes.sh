#!/usr/bin/env bash
# The GTK frontend's scenes beside the Python app's, drawn offscreen from the same host process: a throwaway HOME and
# XDG folders, no ssh (BAUDE_SSH=false), the fake claude (tests/fake_claude.py), the Python host process
# (baude_headless.py serve) on a socket of its own, seeded with fixture.json's chats (seed.py); each scene drawn by the
# Rust app (--snapshot) and by the Python app (python_shot.py), in light and dark, under Default and each theme package
# given. Writes OUT/<scene>-<theme>-<mode>-{python,rust}.png and a side-by-side OUT/<scene>-<theme>-<mode>.png.
# Only the processes it starts are stopped.
#
#   rust/frontend-gtk/scenes/scenes.sh OUT [PACKAGE.baudetheme ...]
#
# Needs Xvfb, dbus-run-session, Python's GTK 4 and libadwaita, Pillow, and the Rust app built
# (cargo build -p frontend-gtk --features gtk).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out=$(realpath -m "$1")
shift
packages=("$@")
bin=${BAUDE_GTK_BIN:-$root/rust/target/debug/frontend-gtk}
mkdir -p "$out"

sandbox=$(mktemp -d /tmp/baude-scenes.XXXXXX)
# (each app's own session bus with no services to start: a desktop notification an ask posts fails at once, not
# by starting whatever notification daemon the machine has, which can't run on Xvfb)
cat >"$sandbox/bus.conf" <<'BUS'
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
BUS
pids=()
cleanup() {
    for pid in "${pids[@]}"; do kill -TERM -- "-$pid" 2>/dev/null || true; done
    sleep 1
    for pid in "${pids[@]}"; do kill -KILL -- "-$pid" 2>/dev/null || true; done
    rm -rf "$sandbox"
}
trap cleanup EXIT

export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_CLAUDE=$root/tests/fake_claude.py FAKE_CLAUDE_LOG=$sandbox/fake.log
export FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1
export BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0
export GSETTINGS_BACKEND=memory NO_AT_BRIDGE=1 GTK_A11Y=none
# (textured themes drawn by GL in software: cairo spills a repeated texture past a card)
export GSK_RENDERER=ngl LIBGL_ALWAYS_SOFTWARE=1
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR"
mkdir -m 700 -p "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
FAKE_ANSWERS=$(python3 -c 'import json, sys; print(json.dumps(json.load(open(sys.argv[1]))["answers"]))' \
    "$here/fixture.json")
export FAKE_ANSWERS

# (the transcript's scenes: their env before the host process starts, their shots after these)
. "$here/transcript.sh"
transcript_env

display=:$((90 + RANDOM % 400))
setsid Xvfb "$display" -screen 0 1600x1000x24 -nolisten tcp >/dev/null 2>&1 &
pids+=($!)
export DISPLAY=$display
setsid python3 "$root/baude_headless.py" serve --no-menu-bar --socket "$BAUDE_RUNTIME_DIR/host.sock" \
    --exit-after-hours 0 >"$sandbox/host.log" 2>&1 </dev/null &
pids+=($!)
for _ in $(seq 100); do [ -S "$BAUDE_RUNTIME_DIR/host.sock" ] && break; sleep 0.2; done
ids=$(python3 "$here/seed.py" "$root" "$BAUDE_RUNTIME_DIR/host.sock" "$here/fixture.json")
id() { python3 -c 'import json, sys; print(json.loads(sys.argv[1])[sys.argv[2]])' "$ids" "$1"; }
proj=$HOME/projects/sessions-proj
size=1250x760

shot() {  # scene theme mode [args for both apps]
    local scene=$1 theme=$2 mode=$3 base
    shift 3
    base="$out/$scene-$theme-$mode"
    local both=(--size "$size" --cwd "$proj" "$@")
    [ "$mode" = dark ] && both+=(--dark)
    local rust=() python=()
    if [ "$theme" != default ]; then
        rust+=(--theme "$package")
        python+=(--theme "$package")
    fi
    # (the Python app first: the settings file it writes, Baude's first save, is the one both read)
    timeout 90 dbus-run-session --config-file="$sandbox/bus.conf" -- python3 "$here/python_shot.py" "$root" "$base-python.png" "${both[@]}" \
        "${python[@]}" >"$base-python.log" 2>&1 || { echo "python $scene $theme $mode failed:"; tail -5 "$base-python.log" || true; }
    timeout 90 dbus-run-session --config-file="$sandbox/bus.conf" -- "$bin" --snapshot "$base-rust.png" "${both[@]}" "${rust[@]}" \
        >"$base-rust.log" 2>&1 || { echo "rust $scene $theme $mode failed:"; grep -m3 -A3 panicked "$base-rust.log" || tail -3 "$base-rust.log"; }
    [ -f "$base-python.png" ] && [ -f "$base-rust.png" ] && python3 "$here/pair.py" "$base-python.png" "$base-rust.png" "$base.png" "$scene · $theme · $mode"
    echo "drew $scene $theme $mode"
}

if [ -z "${CHROME_ONLY:-}" ]; then
package=
[ "${TRANSCRIPT_ONLY:-}" = 1 ] || for mode in light dark; do
    shot chat default "$mode" --session "$(id login)" --panel
    shot empty default "$mode"
    shot long default "$mode" --session "$(id long)"
done
[ "${TRANSCRIPT_ONLY:-}" = 1 ] || for package in "${packages[@]}"; do
    name=$(basename "$package" .baudetheme)
    name=${name%%-*}
    for mode in light dark; do
        shot chat "$name" "$mode" --session "$(id login)" --panel
        shot empty "$name" "$mode"
    done
done
transcript_scenes
fi
# (the chat chrome's: banners, bars, menus, dialogs, tiles)
source "$here/chrome.sh"
