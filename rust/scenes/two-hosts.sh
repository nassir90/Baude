# Two throwaway daemons linked as a mesh by a stand-in for ssh, "Studio" (the app's own) and "Desk", for the scenes that
# need a second host: sourced by new-host.sh and list-follows.sh. No ssh, no agent (the fake claude), nothing of yours
# read; only the processes it starts are stopped.
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}/debug
app=${BAUDE_GPUI_BIN:-$target/frontend-gpui} daemon=${BAUDE_DAEMON_BIN:-$target/baude-daemon}

# Both up, in a folder of their own ($box), stopped as the subshell this is called in ends; "as HOST NAME=VALUE… COMMAND…"
# runs a command as one of them.
two_hosts() {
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
    start_desk() {
        serve desk Desk false >"$box/desk.log" 2>&1 </dev/null & desk=$!; pids+=("$desk")
        for _ in $(seq 100); do [ -S "$box/desk/run/host.sock" ] && break; sleep 0.1; done
    }
    start_desk
    serve studio Studio "$box/ssh" >"$box/studio.log" 2>&1 </dev/null & pids+=("$!")
    for _ in $(seq 100); do [ -S "$box/studio/run/host.sock" ] && break; sleep 0.1; done
}

# seed HOST CHATS.json: chats of the fake claude's put on a host (seed-scenes).
seed() {
    (as "$1" "$target/seed-scenes" "$box/$1/run/host.sock" "$2") >/dev/null 2>"$box/seed.log" || cat "$box/seed.log"
}

# drive SCENE ARGS…: the app run as Studio with them, till it says "SCENE done" (OUT set: till it's drawn that and quit);
# Desk killed once it says $away, and started again once it says $back, if they're set. What it said: $box/app.log.
drive() {
    local scene=$1; shift
    (cd "$box" && as studio BAUDE_SSH=false "$app" "$@") >"$box/app.log" 2>&1 </dev/null & ui=$!; pids+=("$ui")
    for _ in $(seq 240); do
        if [ -n "${away:-}" ] && [ -n "$desk" ] && grep -qx "$away" "$box/app.log"; then
            { kill -9 "$desk"; wait "$desk"; } 2>/dev/null; rm -f "$box/desk/run/host.sock"; desk=
        fi
        if [ -n "${back:-}" ] && [ -z "$desk" ] && grep -qx "$back" "$box/app.log"; then start_desk; fi
        [ -z "${OUT:-}" ] && grep -qE "$scene done|never came|panicked" "$box/app.log" && break
        kill -0 "$ui" 2>/dev/null || break
        sleep 0.25
    done
}
