#!/usr/bin/env bash
# A host picked beside New session, then a message sent: which host the session started on (BaudeInternal#751). Two
# throwaway daemons linked as a mesh by a stand-in for ssh, "Studio" (the app's own) and "Desk"; the real app driven by
# --scene new-host:CASE:Desk (frontend-gpui/src/shell/new_host_scene.rs, which says what each CASE is). No ssh, no
# agent (the fake claude), nothing of yours read; only the processes it starts are stopped.
#
#   rust/scenes/new-host.sh CASE [N]     KEPT=1: Desk picked before the app starts; OUT=PNG: the window then
#
# Fails unless every try lands on Desk (CASE gone, Desk killed: nowhere, its words back in the box and why said).
# Needs cargo build -p baude-daemon -p baude-testkit and -p frontend-gpui --features snapshot (macOS: and
# runtime-shaders).
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}/debug
app=${BAUDE_GPUI_BIN:-$target/frontend-gpui} daemon=${BAUDE_DAEMON_BIN:-$target/baude-daemon}
case=${1:?a CASE: draft, typed, at-once, then-new, new-then, gone}

try() (
    box=$(mktemp -d /tmp/nsh.XXXXXX); pids=()
    cleanup() {
        for p in ${pids[@]+"${pids[@]}"}; do kill "$p" 2>/dev/null; done; sleep 0.5
        for p in ${pids[@]+"${pids[@]}"}; do kill -9 "$p" 2>/dev/null; done; wait 2>/dev/null
        rm -rf "$box"
    }
    trap cleanup EXIT
    for h in studio desk; do mkdir -p "$box/$h"/{home,config,data,state,cache,claude}; mkdir -m 700 "$box/$h"/{run,xrun}; done
    echo 192.0.2.1 >"$box/network"
    cat >"$box/ssh" <<S
#!/bin/sh
while [ "\$1" != -- ]; do shift; done
[ -S "$box/\$2/run/host.sock" ] || { echo "ssh: connect to host \$2 port 22: Connection refused" >&2; exit 255; }
BAUDE_RUNTIME_DIR="$box/\$2/run" exec "$daemon" connect
S
    chmod 700 "$box/ssh"
    as() {  # HOST NAME=VALUE… COMMAND…
        local h=$box/$1; shift
        exec env -i PATH=/usr/bin:/bin ${DISPLAY:+DISPLAY="$DISPLAY"} HOME="$h/home" XDG_CONFIG_HOME="$h/config" \
            XDG_DATA_HOME="$h/data" XDG_STATE_HOME="$h/state" XDG_CACHE_HOME="$h/cache" XDG_RUNTIME_DIR="$h/xrun" \
            BAUDE_RUNTIME_DIR="$h/run" CLAUDE_CONFIG_DIR="$h/claude" BAUDE_LAUNCHERS="$h/apps" BAUDE_BINS="$h/bin" \
            KUBECONFIG="$h/none" DOCKER_HOST="unix://$h/none.sock" BAUDE_CLAUDE="$target/fake-claude" \
            FAKE_CLAUDE_LOG="$h/fake.log" FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1 BAUDE_MENU_BAR=0 \
            BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1 BAUDE_NETWORK_FILE="$box/network" \
            BAUDE_MESH_ADDRESS=off "$@"
    }
    # (Studio's list of links, Desk by the stand-in ssh)
    mkdir -m 700 "$box/studio/server"
    echo '{"links":[{"where":{"via":"ssh","dest":"desk"}}]}' >"$box/studio/server/links.json"
    serve() { as "$1" BAUDE_SSH="$3" "$daemon" serve --mesh --no-menu-bar --name "$2" --group scenes --state "$box/$1/server" \
        --socket "$box/$1/run/host.sock" --exit-after-hours 0; }
    serve desk Desk false >"$box/desk.log" 2>&1 </dev/null & desk=$!; pids+=("$desk")
    for _ in $(seq 100); do [ -S "$box/desk/run/host.sock" ] && break; sleep 0.1; done
    serve studio Studio "$box/ssh" >"$box/studio.log" 2>&1 </dev/null & pids+=("$!")
    for _ in $(seq 100); do [ -S "$box/studio/run/host.sock" ] && break; sleep 0.1; done
    # (a picture: a chat in the left bar, or it's never taken for drawn)
    if [ -n "${OUT:-}" ]; then
        echo '{"folders": {"home": ""}, "chats": [{"key": "tea", "folder": "home", "title": "Tea history", "prompts": ["Search the web for the history of tea"]}], "answers": {}}' >"$box/chats.json"
        (as studio "$target/seed-scenes" "$box/studio/run/host.sock" "$box/chats.json") >/dev/null 2>"$box/seed.log" || cat "$box/seed.log"
    fi
    args=(--light --scene "new-host:$case:Desk")
    if [ -n "${KEPT:-}" ]; then
        id=$(sed -nE 's/.*"id":"([^"]+)".*/\1/p' "$box/desk.log" | head -1)
        mkdir -p "$box/studio/config/baude"
        echo "{\"new_session_host\":\"$id\",\"new_session_host_name\":\"Desk\"}" >"$box/studio/config/baude/settings.json"
    else
        args+=(--cwd "$box/studio/home")
    fi
    [ -n "${OUT:-}" ] && args+=(--size 1100x640 --snapshot "$OUT" --scene "wait:${WAIT:-14000}")
    (cd "$box" && as studio BAUDE_SSH=false "$app" "${args[@]}") >"$box/app.log" 2>&1 </dev/null & ui=$!; pids+=("$ui")
    for _ in $(seq 240); do
        if [ "$case" = gone ] && [ -n "$desk" ] && grep -q "new-host picking" "$box/app.log"; then
            kill -9 "$desk"; rm -f "$box/desk/run/host.sock"; desk=
        fi
        [ -z "${OUT:-}" ] && grep -qE "new-host done|never came|panicked" "$box/app.log" && break
        kill -0 "$ui" 2>/dev/null || break
        sleep 0.25
    done
    said=$(grep -E "new-host $case:|panicked" "$box/app.log" || tail -3 "$box/app.log")
    echo "$said"
    if [ "$case" = gone ]; then
        [[ $said == *"landed on [], box \"Which host is this\", said Some("* ]]
    else
        [[ $said == *'landed on ["Desk"], box "", said None'* ]]
    fi
)

n=${2:-1} tries=()
for _ in $(seq "$n"); do try & tries+=("$!"); done
right=0
for t in "${tries[@]}"; do wait "$t" && right=$((right + 1)); done
echo "$case: $right of $n as it should be"
[ "$right" = "$n" ]
