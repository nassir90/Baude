#!/usr/bin/env bash
# Meta's scenes (schema/ui Meta.panel, MetaShell.region; tests/scenes_chat.py's 66, tests/scenes_panels.py's 98d-98i),
# drawn by the Python app, the gtk-rs app and the GPUI app against one sandboxed host process, Meta's conversation
# put in meta.json by meta_seed.py, its agent the fake claude, in light and dark, under Default and each theme package
# given. Writes
# OUT/<scene>-<theme>-<mode>-{python,gtk,gpui}.png and side-by-side OUT/<scene>-<theme>-<mode>.png. Only the
# processes it starts are stopped. The same sandbox as scenes.sh: a throwaway HOME and XDG folders, no ssh, the fake
# claude.
#
#   rust/frontend-gtk/scenes/meta_scenes.sh OUT [PACKAGE.baudetheme ...]
#
# BAUDE_GTK_BIN / BAUDE_GPUI_BIN: the Rust apps (either left out if it isn't there); SCENES: only these (space-separated);
# VK_ICD_FILENAMES: the Vulkan driver GPUI draws with under Xvfb (lavapipe if not given).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out=$(realpath -m "$1")
shift
packages=("$@")
gtk_bin=${BAUDE_GTK_BIN:-$root/rust/target/debug/frontend-gtk}
gpui_bin=${BAUDE_GPUI_BIN:-$root/rust/target/debug/frontend-gpui}
mkdir -p "$out"

sandbox=$(mktemp -d /tmp/baude-meta-scenes.XXXXXX)
pids=()
cleanup() {
    cp "$sandbox/host.log" "$out/host.log" 2>/dev/null || true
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
export GSK_RENDERER=ngl LIBGL_ALWAYS_SOFTWARE=1
export VK_ICD_FILENAMES=${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/lvp_icd.json}
export BAUDE_SCENE_INJECT=$sandbox/inject
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME/baude" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR"
mkdir -m 700 -p "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
FAKE_ANSWERS=$(python3 -c 'import json, sys; print(json.dumps(json.load(open(sys.argv[1]))["answers"]))' \
    "$here/fixture.json")
export FAKE_ANSWERS

display=:$((100 + RANDOM % 400))
setsid Xvfb "$display" -screen 0 1700x1100x24 -nolisten tcp >/dev/null 2>&1 &
pids+=($!)
export DISPLAY=$display
setsid python3 "$here/scene_host.py" "$root" serve --name lab-mac --no-menu-bar \
    --socket "$BAUDE_RUNTIME_DIR/host.sock" --exit-after-hours 0 >"$sandbox/host.log" 2>&1 </dev/null &
pids+=($!)
for _ in $(seq 100); do [ -S "$BAUDE_RUNTIME_DIR/host.sock" ] && break; sleep 0.2; done
python3 "$here/seed.py" "$root" "$BAUDE_RUNTIME_DIR/host.sock" "$here/fixture.json" >"$sandbox/ids.json"
cp "$sandbox/ids.json" "$out/ids.json"
proj=$HOME/projects/sessions-proj
size=1500x900

gpui_shot() {  # out.png [args]
    local png=$1 ready=$1.ready
    shift
    rm -f "$ready"
    BAUDE_READY_FILE=$ready setsid "$gpui_bin" "$@" >"${png%.png}.log" 2>&1 &
    local pid=$!
    for _ in $(seq 600); do [ -f "$ready" ] && break; kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    sleep 4
    python3 -c 'import os, sys; from PIL import ImageGrab; w, h = map(int, sys.argv[2].split("x")); \
ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).crop((0, 0, w, h)).save(sys.argv[1])' "$png" "$size" || true
    kill -TERM -- "-$pid" 2>/dev/null || kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    rm -f "$ready"
}

shot() {  # scene theme mode page [--do ACTION ...]
    local scene=$1 theme=$2 mode=$3 page=$4 base
    shift 4
    base="$out/$scene-$theme-$mode"
    python3 "$here/meta_seed.py" "$sandbox/ids.json" "$scene"
    local both=(--size "$size" --cwd "$proj")
    local theme_args=()
    [ "$theme" != default ] && theme_args=(--theme "$package")
    local python=("${both[@]}" "${theme_args[@]}") gtk=("${both[@]}" "${theme_args[@]}") gpui=("${both[@]}" "${theme_args[@]}")
    [ "$mode" = dark ] && { python+=(--dark); gtk+=(--dark); gpui+=(--dark); }
    [ "$mode" = light ] && gpui+=(--light)
    [ -n "$page" ] && { python+=(--page "$page"); gtk+=(--page "$page"); gpui+=(--page "$page"); }
    python+=("$@")
    gtk+=("$@")
    gpui+=("$@")
    if [ -z "${SKIP_PYTHON:-}" ]; then
        python3 "$here/meta_seed.py" "$sandbox/ids.json" "$scene"
        timeout 120 dbus-run-session -- python3 "$here/meta_shot.py" "$root" "$base-python.png" "${python[@]}" \
            >"$base-python.log" 2>&1 || { echo "python $scene $theme $mode failed:"; tail -5 "$base-python.log"; }
    fi
    if [ -x "$gtk_bin" ]; then
        python3 "$here/meta_seed.py" "$sandbox/ids.json" "$scene"
        timeout 120 dbus-run-session -- "$gtk_bin" --snapshot "$base-gtk.png" "${gtk[@]}" >"$base-gtk.log" 2>&1 ||
            { echo "gtk $scene $theme $mode failed:"; grep -m3 -A3 -E "panicked|Unknown option" "$base-gtk.log" || tail -3 "$base-gtk.log"; }
    fi
    if [ -x "$gpui_bin" ]; then
        python3 "$here/meta_seed.py" "$sandbox/ids.json" "$scene"
        gpui_shot "$base-gpui.png" "${gpui[@]}"
    fi
    local pics=()
    for app in python gtk gpui; do [ -f "$base-$app.png" ] && pics+=("$base-$app.png"); done
    [ "${#pics[@]}" -gt 0 ] && python3 "$here/sheet.py" "$base.png" "$scene · $theme · $mode" "${pics[@]}" || true
    echo "drew $scene $theme $mode"
}

# scene | page | what it does once up (|-separated --do's)
SCENE_LIST=(
    "meta-main-area|meta|"
    "meta-cards|meta|"
    "meta-cards-undone|meta|"
    "meta-edit|meta|"
    "meta-select|meta|select-all"
    "meta-form|meta|form:add_host"
    "meta-ask|meta|send:show me the files in this folder"
    "meta-live|meta|send:META TOOL make_group {\"name\": \"Reviews\"} ;; move_chats {\"chats\": [\"Login bug\", \"Refactor settings\"], \"group\": \"Reviews\"}"
    "meta-shell||shell-type:make a group called Reviews"
    "meta-shell-working||meta-shell|busy:make a group called Reviews"
    "meta-shell-answer||meta-shell|busy:which hosts can a chat start on?|reply:Just this machine (local): no other host is added yet."
    "meta-shell-form||meta-shell|busy:add my build box as a host|form:add_host"
    "meta-shell-done||meta-shell|busy:make a group called Reviews|act:Reviews"
)

run_scenes() {  # theme
    local theme=$1 entry scene page acts mode
    for entry in "${SCENE_LIST[@]}"; do
        IFS='|' read -r scene page acts <<<"$entry"
        if [ -n "${SCENES:-}" ] && [[ " $SCENES " != *" $scene "* ]]; then continue; fi
        local dos=()
        IFS='|' read -r -a parts <<<"${entry#*|*|}"
        for a in "${parts[@]}"; do [ -n "$a" ] && dos+=(--do "$a"); done
        for mode in ${MODES:-light dark}; do
            shot "$scene" "$theme" "$mode" "$page" "${dos[@]}"
        done
    done
}

package=
run_scenes default
for package in "${packages[@]}"; do
    name=$(basename "$package" .baudetheme)
    run_scenes "${name%%-*}"
done
