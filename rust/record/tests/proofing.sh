# Run with bash from the repo root, with English spelling on: macOS's own, or on Linux Enchant 2 with an English
# dictionary, and harper-ls on PATH (on a display of its own: xvfb-run). Build record-gpui with runtime-shaders and
# snapshot first.
set -eu
dest=${1:-$(mktemp -d "${TMPDIR:-/tmp}/proofing.XXXXXXXX")}
mkdir -p "$dest"
scene() (
# Run from the checkout root with the snapshot-enabled Record executable.
set -eu
sandbox=$(mktemp -d "${TMPDIR:-/tmp}/record-page.XXXXXXXX")
trap 'rm -rf "$sandbox"' EXIT
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1
unset WAYLAND_DISPLAY
export RECORD_DATA="$sandbox/records"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/baude" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR" "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR" "$RECORD_DATA"
echo '{"signal_chats":{"sample":[false,false]}}' > "$XDG_CONFIG_HOME/baude/settings.json"
test "$HOME" = "$sandbox/home" && test "$BAUDE_SNAPSHOT_RENDER" = 1 || exit 1

cat >"$RECORD_DATA/records.json" <<'JSON'
{"records":[{"id":"log","name":"Field notes","pages":{"Home":"# Field observations\n\nWe checked the brigde after the storm.\n\nThe the path leads to the station.\n\nSkip `brigde`, [[brigde]] and https://example.org/brigde.\n\nAdd a `verbose` option to it. `cargo` was missing.\n\nWe met at noon. 3 people came, 12 left."},"page":"Home","open":["Home"]}],"notes":"markdown","open":"log","zoom":1.3}
JSON
RECORD_ACT="$2" rust/target/debug/record-gpui --snapshot "$1/$2.png" --size 1100x850 --scene light --scene right-shut >"$1/$2.log" 2>&1 || { tail "$1/$2.log";exit 1; }
if [[ $2 == proof-* ]]; then grep -F "Proofing passed ${2#proof-}" "$1/$2.log"; fi
)
for mode in proof-show proof-menu proof-fix proof-off settings; do scene "$dest" "$mode"; done
echo "$dest"
