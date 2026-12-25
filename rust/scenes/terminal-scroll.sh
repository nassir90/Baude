#!/usr/bin/env bash
# Multiplex scrolled back over a program's output, drawn offscreen: by a touchpad's small moves (30 of 3 pixels each),
# partway through a wheel's click, and over a program that scrolls itself (less). A HOME and XDG folders of its own.
# Writes OUT/<case>.png.
#
#   rust/scenes/terminal-scroll.sh OUT [touchpad|touchpad-dark|wheel|less ...]
#
# Needs multiplex-gpui built with the snapshot feature (on macOS runtime-shaders too): MULTIPLEX_BIN, else target/debug's.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bin=${MULTIPLEX_BIN:-${CARGO_TARGET_DIR:-$here/../target}/debug/multiplex-gpui}
mkdir -p "$1"
out=$(cd "$1" && pwd)
shift
[ $# -gt 0 ] || set -- touchpad touchpad-dark wheel less
sandbox=$(mktemp -d /tmp/terminal-scroll.XXXXXX)
trap 'rm -rf "$sandbox"' EXIT
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data XDG_STATE_HOME=$sandbox/state
export XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run BAUDE_RUNTIME_DIR=$sandbox/r
export BAUDE_SNAPSHOT_RENDER=1 BAUDE_UPDATE=0 BAUDE_SSH=false BAUDE_NO_THEME=1 LESSHISTFILE=-
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME"
mkdir -m 700 -p "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
# (the name in the window's bar: never this machine's)
printf '{"pid": %d, "me": {"name": "studio"}}' $$ >"$BAUDE_RUNTIME_DIR/mesh-endpoints.json"
cat >"$HOME/readings.sh" <<'SH'
stations=(Weir "Old mill" "Kiln Lane" Ford Lock "Heron Pool" "Beech Wood" Chapel)
for n in $(seq 1 120); do
    printf '\033[2m%4d\033[0m  \033[3%dm%-12s\033[0m rain %2d mm   battery 3.%d V\n' "$n" $((1 + n % 6)) "${stations[n % 8]}" $((n * 7 % 13)) $((n % 9))
done
SH
for case in "$@"; do
    dark=() command='bash readings.sh; exec sleep 60'
    moves=$(printf 'wheel=3 %.0s' $(seq 30))
    case $case in
        touchpad) ;;
        touchpad-dark) dark=(--dark) ;;
        wheel) moves="clicks=1" ;;
        less) command='bash readings.sh > all.txt; exec less -R +G all.txt' ;;
    esac
    BAUDE_POINTER="450:300 $moves" "$bin" --snapshot "$out/$case.png" --size 760x420 --cwd "$HOME" ${dark[@]+"${dark[@]}"} --title Readings -- \
        /bin/bash -c "$command" >"$sandbox/log" 2>&1 || { cat "$sandbox/log"; exit 1; }
    [ -f "$out/$case.png" ] || { cat "$sandbox/log"; exit 1; }
    echo "$case: drawn"
done
