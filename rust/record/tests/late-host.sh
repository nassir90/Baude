set -eu
sandbox=$(mktemp -d "${TMPDIR:-/tmp}/latehost.XXXXXX")
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1
# (on Linux: on the display it's given, xvfb-run's, not a Wayland session's)
unset WAYLAND_DISPLAY
mkdir -p "$HOME" "$XDG_CONFIG_HOME/baude" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR" "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
mkdir -p "$HOME/projects/sample"
echo "{}" > "$XDG_CONFIG_HOME/baude/settings.json"
test "$HOME" = "$sandbox/home" && test "$BAUDE_SNAPSHOT_RENDER" = 1 || exit 1
export RECORD_DATA="$sandbox/records"
mkdir -p "$RECORD_DATA"
touch "$RECORD_DATA/.late-host-fixture"
RECORD_ACT=late-host "$1" --snapshot "$sandbox/check.png" --size 1100x720 --scene light >"$sandbox/check.log" 2>&1 || { tail "$sandbox/check.log"; exit 1; }
grep "Late host check passed" "$sandbox/check.log" || { tail "$sandbox/check.log"; exit 1; }
