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

# (SCENES_DISPLAY: a display known to be free on a shared machine; a random one may be taken)
display=${SCENES_DISPLAY:-:$((90 + RANDOM % 400))}
[ -e "/tmp/.X11-unix/X${display#:}" ] && { echo "display $display is in use"; exit 1; }
setsid Xvfb "$display" -screen 0 1600x1000x24 -nolisten tcp >/dev/null 2>&1 &
pids+=($!)
export DISPLAY=$display
setsid python3 "$root/baude_headless.py" serve --no-menu-bar --name studio --socket "$BAUDE_RUNTIME_DIR/host.sock" \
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
    # (a menu's popover is a surface of its own, not in a window's snapshot: the screen grabbed for it)
    case "$scene" in menu*) export BAUDE_GRAB_SCREEN=1 ;; *) unset BAUDE_GRAB_SCREEN ;; esac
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
    if [ -n "${BAUDE_GPUI_BIN:-}" ]; then  # (the GPUI app too: its own flags, a ready file, the screen grabbed)
        local gpui=(--size "$size" --cwd "$proj")
        [ "$mode" = dark ] && gpui+=(--dark) || gpui+=(--light)
        [ "$theme" != default ] && gpui+=(--theme "$package")
        local args=("$@") i
        for ((i = 0; i < ${#args[@]}; i++)); do
            case "${args[i]}" in
                --session) gpui+=(--chat "${args[i+1]}"); i=$((i+1)) ;;
                --dark) ;;
                *) gpui+=("${args[i]}") ;;
            esac
        done
        rm -f "$base-gpui.ready"
        BAUDE_READY_FILE="$base-gpui.ready" VK_ICD_FILENAMES=${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/nvidia_icd.json} \
            setsid env -u WAYLAND_DISPLAY "$BAUDE_GPUI_BIN" "${gpui[@]}" >"$base-gpui.log" 2>&1 </dev/null &
        local gp=$!
        # (GPUI reads X events only as its socket wakes it: the display's pointer moved now and then: nudge.py)
        python3 "$here/nudge.py" ${size%x*} ${size#*x} 75 &
        local nudger=$!
        for _ in $(seq 120); do [ -f "$base-gpui.ready" ] && break; sleep 0.5; done
        sleep 1.5
        # (GPUI_KEYS: keys pressed in the GPUI window before it's grabbed, as "Tab Tab": keys.py)
        # (the nudger stopped first: with no window manager the keys go where the pointer is, and it moves it off)
        if [ -n "${GPUI_KEYS:-}" ]; then
            kill "$nudger" 2>/dev/null || true
            python3 "$here/keys.py" $GPUI_KEYS
            sleep 1.5
        fi
        python3 -c "import sys; from PIL import ImageGrab; w, h = map(int, sys.argv[2].split('x')); ImageGrab.grab(bbox=(0, 0, w, h)).save(sys.argv[1])" \
            "$base-gpui.png" "$size" || echo "gpui $scene $theme $mode: no grab"
        kill "$nudger" 2>/dev/null || true
        kill -TERM -- "-$gp" 2>/dev/null || kill "$gp" 2>/dev/null || true
        sleep 0.5
    fi
    [ -f "$base-python.png" ] && [ -f "$base-rust.png" ] && python3 "$here/pair.py" "$base-python.png" "$base-rust.png" "$base.png" "$scene · $theme · $mode" ${BAUDE_GPUI_BIN:+"$base-gpui.png"}
    echo "drew $scene $theme $mode"
}

if [ -z "${CHROME_ONLY:-}" ]; then
package=
if [ "${SCENES:-}" = settings ]; then
    # (a fixture subscription beside the CLI default: a token account, which says its usage comes after a message)
    python3 - "$root" "$BAUDE_RUNTIME_DIR/host.sock" <<'PY' || echo "no fixture account"
import json, socket, sys
sock = socket.socket(socket.AF_UNIX)
sock.connect(sys.argv[2])
f = sock.makefile("rw")
f.write(json.dumps({"op": "hello", "client": "scenes", "req": 0}) + "\n")
f.write(json.dumps({"op": "accounts", "what": "add", "provider": "claude", "name": "Work",
                    "token": "sk-ant-oat01-fixture-token", "req": 1}) + "\n")
f.flush()
for line in f:
    m = json.loads(line)
    if m.get("req") == 1:
        print("fixture account:", m.get("error") or "added")
        break
PY
    # (Settings, its pages, the dialogs ☰ opens and ☰ itself: BaudeInternal#594)
    settings_scenes=(settings settings:subscriptions settings:dependencies settings:telemetry settings:access
                     changelog mesh feedback capture menu "bot-settings:$(id login)" "chat-access:$(id login)"
                     waiting-for)
    # (ONLY: some of them; "{login}" there the seeded chat's id, as in "bot-settings:{login}")
    [ -n "${ONLY:-}" ] && read -r -a settings_scenes <<<"${ONLY//\{login\}/$(id login)}"
    for package in "" "${packages[@]}"; do
        name=default
        if [ -n "$package" ]; then name=$(basename "$package" .baudetheme); name=${name%%-*}; fi
        for mode in ${MODES:-light dark}; do
            for scene in "${settings_scenes[@]}"; do
                shot "$(echo "$scene" | sed 's/:/-/' | cut -c1-30)" "$name" "$mode" \
                    --session "$(id login)" --open "$scene"
            done
        done
    done
    exit 0
fi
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
