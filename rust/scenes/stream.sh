#!/usr/bin/env bash
# A video on another host opened, played and moved along (BaudeInternal#761): two throwaway daemons linked as a mesh by a
# stand-in for ssh, "Studio" (the app's own) and "Desk", which has the video, the link between them held to RATE bytes a
# second (throttle.py); the real app driven by --scene stream:Desk:VIDEO (frontend-gpui/src/shell/stream_scene.rs). Says
# how long the first frame, playing, and playing again at 80% took, what the link carried by then, and the most memory
# the app had. No ssh, no agent, nothing of yours read; only the processes it starts are stopped.
#
#   rust/scenes/stream.sh VIDEO [RATE]     SHOTS=DIR: the window drawn there at each step; DARK=1; PLAYS=SECONDS;
#   TELLS=1: where it is said at each step (each keeps a picture: the memory said is then not the app's own);
#   AWAY=SECONDS: nothing reaches Desk for so long once it plays;
#   CUT=1: the link goes quiet once it plays, is back once that's said, and ▶ is pressed; OLD=1: Desk answers as a host too old to say where a part starts does
#   CARDS="VIDEO…": a chat on Desk whose reply links these and VIDEO open meanwhile: drawn before VIDEO's opened (SHOTS'
#   0-cards) and once it's played and closed (7-closed); with ONLY=PNG, just that chat drawn, WAIT ms after it's there
#   (for an app from before this scene), and with FILES=1 the chat's folder in Files beside it, as a gallery
#
# Needs cargo build -p baude-daemon -p baude-testkit and -p frontend-gpui --features snapshot (macOS: and
# runtime-shaders), and python3. Make a video with ffmpeg; never one of a person's.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/../target}/debug
app=${BAUDE_GPUI_BIN:-$target/frontend-gpui} daemon=${BAUDE_DAEMON_BIN:-$target/baude-daemon}
video=$(cd "$(dirname "${1:?a VIDEO}")" && pwd)/$(basename "$1") rate=${2:-4000000}
python=$(command -v python3)

box=$(mktemp -d /tmp/bst.XXXXXX); pids=()
cleanup() {
    [ -n "${KEEP_LOG:-}" ] && cp "$box/app.log" "$KEEP_LOG"
    for p in ${pids[@]+"${pids[@]}"}; do kill "$p" 2>/dev/null; done; sleep 0.5
    for p in ${pids[@]+"${pids[@]}"}; do kill -9 "$p" 2>/dev/null; done; wait 2>/dev/null
    rm -rf "$box"
}
trap cleanup EXIT; trap 'exit 1' TERM INT
for h in studio desk; do mkdir -p "$box/$h"/{home,config,data,state,cache,claude}; mkdir -m 700 "$box/$h"/{run,xrun}; done
mkdir "$box/desk/home/clips"
ln "$video" "$box/desk/home/clips/" 2>/dev/null || cp "$video" "$box/desk/home/clips/"
names="- [$(basename "$1")]($(basename "$1"))"
for v in ${CARDS:-}; do
    ln "$v" "$box/desk/home/clips/" 2>/dev/null || cp "$v" "$box/desk/home/clips/"
    names+="\n- [$(basename "$v")]($(basename "$v"))"
done
links='{"Show me the garden films": "Here they are:\n\n'"$names"'"}'
echo 192.0.2.1 >"$box/network"
old=
[ -n "${OLD:-}" ] && old=$'| perl -pe \'BEGIN { $| = 1 } s/,\\\\?"offset\\\\?":\\s*\\d+// if /"truncated\\\\?":/\''
cat >"$box/ssh" <<S
#!/bin/sh
while [ "\$1" != -- ]; do shift; done
[ -e "$box/sent.away" ] && { echo "ssh: connect to host \$2 port 22: No route to host" >&2; exit 255; }
[ -S "$box/\$2/run/host.sock" ] || { echo "ssh: connect to host \$2 port 22: Connection refused" >&2; exit 255; }
BAUDE_RUNTIME_DIR="$box/\$2/run" "$daemon" connect $old | "$python" "$here/throttle.py" "$rate" "$box/sent"
S
chmod 700 "$box/ssh"
as() {  # HOST NAME=VALUE… COMMAND…
    local h=$box/$1; shift
    exec env -i PATH=/usr/bin:/bin ${DISPLAY:+DISPLAY="$DISPLAY"} HOME="$h/home" XDG_CONFIG_HOME="$h/config" \
        XDG_DATA_HOME="$h/data" XDG_STATE_HOME="$h/state" XDG_CACHE_HOME="$h/cache" XDG_RUNTIME_DIR="$h/xrun" \
        BAUDE_RUNTIME_DIR="$h/run" CLAUDE_CONFIG_DIR="$h/claude" BAUDE_LAUNCHERS="$h/apps" BAUDE_BINS="$h/bin" \
        KUBECONFIG="$h/none" DOCKER_HOST="unix://$h/none.sock" BAUDE_CLAUDE="$target/fake-claude" FAKE_ANSWERS="$links" \
        FAKE_CLAUDE_LOG="$h/fake.log" FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1 BAUDE_MENU_BAR=0 \
        BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1 BAUDE_NETWORK_FILE="$box/network" \
        BAUDE_MESH_ADDRESS=off "$@"
}
mkdir -m 700 "$box/studio/server"
echo '{"links":[{"where":{"via":"ssh","dest":"desk"}}]}' >"$box/studio/server/links.json"
serve() { as "$1" BAUDE_SSH="$3" "$daemon" serve --mesh --no-menu-bar --name "$2" --group scenes --state "$box/$1/server" \
    --socket "$box/$1/run/host.sock" --exit-after-hours 0; }
serve desk Desk false >"$box/desk.log" 2>&1 </dev/null & pids+=("$!")
serve studio Studio "$box/ssh" >"$box/studio.log" 2>&1 </dev/null & pids+=("$!")
asked="Search the web for the history of tea"
[ -n "${CARDS:-}" ] && asked="Show me the garden films"
for h in desk studio; do
    for _ in $(seq 100); do [ -S "$box/$h/run/host.sock" ] && break; sleep 0.1; done
    folder=; [ "$h" = desk ] && folder=clips
    echo '{"folders": {"f": "'"$folder"'"}, "chats": [{"key": "tea", "folder": "f", "title": "Garden film", "prompts": ["'"$asked"'"]}], "answers": {}}' >"$box/$h.json"
    (as "$h" "$target/seed-scenes" "$box/$h/run/host.sock" "$box/$h.json") >"$box/$h.ids" 2>"$box/seed.log" || cat "$box/seed.log"
done
args=(--size "${SIZE:-1100x700}" --cwd "$box/studio/home")
[ -n "${CARDS:-}" ] && args+=(--session "$(sed -E 's/.*"tea": *"([^"]+)".*/\1/' "$box/desk.ids")")
if [ -n "${ONLY:-}" ]; then args+=(--snapshot "$ONLY" --scene "wait:${WAIT:-20000}" ${FILES:+--scene linked-files:./ --scene files-gallery})
else args+=(--scene "stream:Desk:$box/desk/home/clips/$(basename "$video")"); fi
[ -n "${DARK:-}" ] && args+=(--dark) || args+=(--light)
[ -n "${SHOTS:-}" ] && mkdir -p "$SHOTS" && SHOTS=$(cd "$SHOTS" && pwd)
(cd "$box" && as studio BAUDE_SSH=false BAUDE_SCENE_SENT="$box/sent" BAUDE_SCENE_PLAYS="${PLAYS:-6}" ${TELLS:+BAUDE_SCENE_TELLS=1} \
    ${SHOTS:+BAUDE_SCENE_SHOTS="$SHOTS"} "$app" "${args[@]}") >>"$box/app.log" 2>&1 </dev/null & ui=$!; pids+=("$ui")
most=0 first=
while kill -0 "$ui" 2>/dev/null; do
    # (the app is the subshell's own: it execs)
    now=$(ps -o rss= -p "$ui" 2>/dev/null | tr -d ' ')
    [ -z "$first" ] && grep -q "link up" "$box/app.log" && first=$now
    [ "${now:-0}" -gt "$most" ] && most=$now
    # (CUT=1: the link goes quiet once it's playing, till the scene says it's back)
    if [ -n "${CUT:-}${AWAY:-}" ] && grep -q "playing:" "$box/app.log"; then
        [ -n "${CUT:-}" ] && touch "$box/sent.cut"
        [ -n "${AWAY:-}" ] && touch "$box/sent.away" && back=$((SECONDS + AWAY))
        CUT='' AWAY=''
    fi
    [ -n "${back:-}" ] && [ "$SECONDS" -ge "$back" ] && back= && rm -f "$box/sent.away" && echo "T $(($(date +%s) % 1000))000 back" >>"$box/app.log"
    grep -qE "stream done|stream: never|panicked" "$box/app.log" && break
    sleep 0.25
done
[ -n "${ONLY:-}" ] && { echo "$(cat "$box/sent" 2>/dev/null) bytes sent"; exit; }
echo "$(basename "$video") at $rate bytes a second"
grep -E "^stream|panicked|linked file" "$box/app.log" || { tail -5 "$box/app.log" "$box/studio.log"; }
echo "memory: $((${first:-0} / 1024)) MB before, $((most / 1024)) MB at most"
grep -q "stream done" "$box/app.log"
