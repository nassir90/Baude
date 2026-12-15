#!/usr/bin/env bash
# The GTK frontend's scenes, drawn offscreen: a throwaway HOME and XDG folders, no ssh (BAUDE_SSH=false), the fake
# claude (rust/testkit's fake-claude), the Rust daemon on a socket of its own, seeded with fixture.json's chats
# (seed-scenes); each scene drawn by the app (--snapshot), in light and dark, under Default and each theme package
# given. Writes OUT/<scene>-<theme>-<mode>-rust.png (and -gpui.png with BAUDE_GPUI_BIN). Only the processes it starts
# are stopped. No Python.
#
#   rust/frontend-gtk/scenes/scenes.sh OUT [PACKAGE.baudetheme ...]
#
# Needs Xvfb, dbus-run-session, and the Rust suite built (cargo build -p frontend-gtk --features gtk -p baude-daemon
# -p baude-testkit); for GPUI, xdotool and ImageMagick's import.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out=$(realpath -m "$1")
shift
packages=("$@")
target=${CARGO_TARGET_DIR:-$root/rust/target}/debug
bin=${BAUDE_GTK_BIN:-$target/frontend-gtk}
daemon=${BAUDE_DAEMON_BIN:-$target/baude-daemon}
seed=$target/seed-scenes
mkdir -p "$out"

sandbox=$(mktemp -d /tmp/baude-scenes.XXXXXX)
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
export BAUDE_SSH=false BAUDE_CLAUDE=$target/fake-claude FAKE_CLAUDE_LOG=$sandbox/fake.log
export FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1
export BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0
export GSETTINGS_BACKEND=memory NO_AT_BRIDGE=1 GTK_A11Y=none
# (textured themes drawn by GL in software: cairo spills a repeated texture past a card)
export GSK_RENDERER=ngl LIBGL_ALWAYS_SOFTWARE=1
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR"
mkdir -m 700 -p "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
FAKE_ANSWERS=$("$seed" --answers "$here/fixture.json")
export FAKE_ANSWERS

display=:$((90 + RANDOM % 400))
setsid Xvfb "$display" -screen 0 1600x1000x24 -nolisten tcp >/dev/null 2>&1 &
pids+=($!)
export DISPLAY=$display
setsid "$daemon" serve --no-menu-bar --name studio --state "$sandbox/server" --socket "$BAUDE_RUNTIME_DIR/host.sock" \
    --exit-after-hours 0 >"$sandbox/host.log" 2>&1 </dev/null &
pids+=($!)
for _ in $(seq 100); do [ -S "$BAUDE_RUNTIME_DIR/host.sock" ] && break; sleep 0.2; done
ids=$("$seed" "$BAUDE_RUNTIME_DIR/host.sock" "$here/fixture.json")
id() { sed -E 's/.*"'"$1"'":"([^"]+)".*/\1/' <<<"$ids"; }
# (SCENE_SETUP: a script sourced here, the host up and seeded, to add what a scene needs: more hosts, their
# servers.json; a process it starts goes in pids to be stopped)
[ -n "${SCENE_SETUP:-}" ] && source "$SCENE_SETUP"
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
    local rust=()
    [ "$theme" != default ] && rust+=(--theme "$package")
    timeout 90 dbus-run-session -- "$bin" --snapshot "$base-rust.png" "${both[@]}" "${rust[@]}" \
        >"$base-rust.log" 2>&1 || { echo "rust $scene $theme $mode failed:"; grep -m3 -A3 panicked "$base-rust.log"; }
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
        # (GPUI reads X events only as its socket wakes it: the display's pointer moved now and then)
        (while :; do xdotool mousemove $((RANDOM % ${size%x*})) $((RANDOM % ${size#*x})); sleep 0.075; done) &
        local nudger=$!
        for _ in $(seq 120); do [ -f "$base-gpui.ready" ] && break; sleep 0.5; done
        sleep 1.5
        # (GPUI_KEYS: keys pressed in the GPUI window before it's grabbed, as "Tab Tab")
        # (the nudger stopped first: with no window manager the keys go where the pointer is, and it moves it off)
        if [ -n "${GPUI_KEYS:-}" ]; then
            kill "$nudger" 2>/dev/null || true
            xdotool key --delay 150 $GPUI_KEYS
            sleep 1.5
        fi
        import -window root -crop "${size}+0+0" "$base-gpui.png" || echo "gpui $scene $theme $mode: no grab"
        kill "$nudger" 2>/dev/null || true
        kill -TERM -- "-$gp" 2>/dev/null || kill "$gp" 2>/dev/null || true
        sleep 0.5
    fi
    echo "drew $scene $theme $mode"
}

package=
if [ -n "${SHOT:-}" ]; then
    # (one scene, light, for a fix round's before and after: chat, empty, long, or what --open takes; "{login}" the
    # seeded chat's id)
    case "$SHOT" in
        chat) shot chat default light --session "$(id login)" --panel ;;
        empty) shot empty default light ;;
        markdown-file) shot markdown-file default light --session "$(id login)" --open markdown-file ;;
        reply-bar) shot reply-bar default light --session "$(id login)" --open ask-long:reply ;;
        ask-long) shot ask-long default light --session "$(id login)" --open ask-long ;;
        page-editor) shot page-editor default light --session "$(id login)" --open page-editor ;;
        inbox-reply) shot inbox-reply default light --session "$(id login)" --open inbox-reply ;;
        transcript-search) shot transcript-search default light --session "$(id login)" --open "transcript-search:files" ;;
        ask-done) shot ask-done default light --session "$(id login)" --open ask-done ;;
        ask-in-chat) shot ask-in-chat default light --session "$(id login)" --open ask-in-chat ;;
        ask-in-chat-dark) shot ask-in-chat default dark --session "$(id login)" --open ask-in-chat ;;
        revert) shot revert default light --session "$(id login)" --open revert ;;
        # (⌘P's picker over a split window; the same window with its terminal Alt-dragged onto the chat's middle, swapped)
        pane-picker) shot pane-picker default light --session "$(id login)" --scene split-main:terminal:right --open pane-picker ;;
        pane-split) shot pane-split default light --session "$(id login)" --scene split-main:terminal:right ;;
        pane-snap) shot pane-snap default light --session "$(id login)" --scene split-main:terminal:right --open pane-move:terminal-1:chat:below ;;
        pane-swap) shot pane-swap default light --session "$(id login)" --scene split-main:terminal:right --open pane-move:terminal-1:chat ;;
        long) shot long default light --session "$(id long)" ;;
        *) target=${SHOT//\{login\}/$(id login)}
           shot "$(echo "$SHOT" | tr -c 'A-Za-z0-9_.\n-' '-' | cut -c1-40)" default light --session "$(id login)" --open "$target" ;;
    esac
    exit 0
fi
if [ "${SCENES:-}" = settings ]; then
    # (a fixture subscription beside the CLI default: a token account, which says its usage comes after a message)
    "$seed" --account "$BAUDE_RUNTIME_DIR/host.sock" || echo "no fixture account"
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
if [ "${SCENES:-}" = themes ]; then
    # (a theme's skin and scene: the main window with the sidebar and the side panel's shelf, the empty chat over the
    # scene, the Inbox, and a dialog over it all: BaudeInternal#608)
    for package in "" "${packages[@]}"; do
        name=default
        if [ -n "$package" ]; then name=$(basename "$package" .baudetheme); name=${name%%-*}; fi
        for mode in ${MODES:-light dark}; do
            shot chat "$name" "$mode" --session "$(id login)" --panel
            shot empty "$name" "$mode"
            shot inbox "$name" "$mode" --open inbox
            shot settings "$name" "$mode" --session "$(id login)" --open settings
        done
    done
    exit 0
fi
package=
for mode in light dark; do
    shot chat default "$mode" --session "$(id login)" --panel
    shot empty default "$mode"
    shot long default "$mode" --session "$(id long)"
done
for package in "${packages[@]}"; do
    name=$(basename "$package" .baudetheme)
    name=${name%%-*}
    for mode in light dark; do
        shot chat "$name" "$mode" --session "$(id login)" --panel
        shot empty "$name" "$mode"
    done
done
