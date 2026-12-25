set -eu
if test -z "${REVIEW_CASE:-}"; then
    for mode in page two green unmatched down newline quote list duplicate long table meta card accept reject keys rename step delete restore; do
        REVIEW_CASE="$mode" bash "$0" "$1"
    done
    exit 0
fi
sandbox=$(mktemp -d "${TMPDIR:-/tmp}/record-review.XXXXXX")
trap 'python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1])" "$sandbox"' EXIT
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
touch "$RECORD_DATA/.decisions"
export REVIEW_CASE=${REVIEW_CASE:-page}
RECORD_ACT=page-decisions "$1" --snapshot "$sandbox/check.png" --size 1100x720 --scene "${REVIEW_THEME:-light}" >"$sandbox/check.log" 2>&1 || { tail "$sandbox/check.log"; exit 1; }
grep "Decision check passed $REVIEW_CASE" "$sandbox/check.log" || { tail "$sandbox/check.log"; exit 1; }
if test -n "${REVIEW_OUTPUT:-}"; then
    mkdir -p "$REVIEW_OUTPUT"
    cp "$sandbox/check.png" "$REVIEW_OUTPUT/$REVIEW_CASE-${REVIEW_THEME:-light}.png"
fi
