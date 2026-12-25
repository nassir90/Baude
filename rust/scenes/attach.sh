#!/usr/bin/env bash
# A file attached to a chat and sent (BaudeInternal#771): two throwaway daemons linked as a mesh by a stand-in for ssh,
# "Studio" (the app's own) and "Desk", the link between them held to RATE bytes a second each way (throttle.py); the real
# app driven by --scene send-file:HOST:FILE (frontend-gpui/src/shell/attach_scene.rs). Says how long attaching and sending
# took, what the link carried, the most memory the app and each daemon had, and what the chat's agent (a fake claude) was
# given: whether the file its message names is there, of the same size and sha256. No ssh, no agent, nothing of yours read
# or written; only the processes it starts are stopped.
#
#   rust/scenes/attach.sh FILE [HOST] [RATE]     HOST: Desk (the far one) or Studio; SHOTS=DIR: the window drawn there at
#   each step; DARK=1; CUT=SECONDS: the link goes quiet that long after 3 s; STATE=DIR: Desk's state kept there (a small
#   disk's folder, say); CANCEL=1: Cancel pressed under it on its way, and it sent again; KEEP=DIR: the logs copied there; OLD=1: Desk
#   answers as a host that takes no files does; BOT=1: the chat's a Bot's; ASK=1: not sent, but shown: the chat's agent
#   raises an ask with it as its picture (its own ask_user tool, on HOST), and the app opens the ask: a video or a picture
#
# Needs cargo build -p baude-daemon -p baude-testkit and -p frontend-gpui --features snapshot (macOS: and
# runtime-shaders), and python3. Make a file with ffmpeg; never one of a person's.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/../target}/debug
app=${BAUDE_GPUI_BIN:-$target/frontend-gpui} daemon=${BAUDE_DAEMON_BIN:-$target/baude-daemon}
file=$(cd "$(dirname "${1:?a FILE}")" && pwd)/$(basename "$1") to=${2:-Desk} rate=${3:-4000000}
python=$(command -v python3)

box=$(mktemp -d /tmp/bat.XXXXXX); pids=()
cleanup() {
    for p in ${pids[@]+"${pids[@]}"}; do kill "$p" 2>/dev/null; done; sleep 0.5
    for p in ${pids[@]+"${pids[@]}"}; do kill -9 "$p" 2>/dev/null; done; wait 2>/dev/null
    [ -n "${KEEP:-}" ] && mkdir -p "$KEEP" && cp "$box"/*.log "$box"/*/fake.log "$KEEP" 2>/dev/null
    rm -rf "$box"
}
trap cleanup EXIT
for h in studio desk; do mkdir -p "$box/$h"/{home,config,data,state,cache,claude}; mkdir -m 700 "$box/$h"/{run,xrun}; done
[ -n "${STATE:-}" ] && ln -s "$STATE" "$box/desk/server"
echo 192.0.2.1 >"$box/network"
old=
[ -n "${OLD:-}" ] && old=$'| perl -pe \'BEGIN { $| = 1 } s/\\\\?"takes_files\\\\?":true,?//g\''
cat >"$box/ssh" <<S
#!/bin/sh
while [ "\$1" != -- ]; do shift; done
[ -S "$box/\$2/run/host.sock" ] || { echo "ssh: connect to host \$2 port 22: Connection refused" >&2; exit 255; }
"$python" "$here/throttle.py" "$rate" "$box/sent" | BAUDE_RUNTIME_DIR="$box/\$2/run" "$daemon" connect $old | "$python" "$here/throttle.py" "$rate" "$box/back"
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
mkdir -m 700 "$box/studio/server"
echo '{"links":[{"where":{"via":"ssh","dest":"desk"}}]}' >"$box/studio/server/links.json"
serve() { as "$1" BAUDE_SSH="$3" "$daemon" serve --mesh --no-menu-bar --name "$2" --group scenes --state "$box/$1/server" \
    --socket "$box/$1/run/host.sock" --exit-after-hours 0; }
serve desk Desk false >"$box/desk.log" 2>&1 </dev/null & desk=$!; pids+=("$desk")
serve studio Studio "$box/ssh" >"$box/studio.log" 2>&1 </dev/null & studio=$!; pids+=("$studio")
for h in desk studio; do
    for _ in $(seq 100); do [ -S "$box/$h/run/host.sock" ] && break; sleep 0.1; done
    echo '{"folders": {"f": ""}, "chats": [{"key": "tea", "folder": "f", "title": "Room plan", '"${BOT:+\"bot\": \"Juniper\", }"'"prompts": ["Search the web for the history of tea"]}], "answers": {}}' >"$box/$h.json"
    (as "$h" "$target/seed-scenes" "$box/$h/run/host.sock" "$box/$h.json") >/dev/null 2>"$box/seed.log" || cat "$box/seed.log"
done
if [ -n "${ASK:-}" ]; then
    asks=$(echo "$to" | tr 'A-Z' 'a-z')
    (as "$asks" BAUDE_SESSION="$(ls "$box/$asks/server/sessions" | sed -n 's/\.json$//p' | head -1)" "$python" - "$daemon" "$box/$asks/run/host.sock" "$file" <<'P'
import json, os, resource, subprocess, sys, time
daemon, socket, file = sys.argv[1:]
tools = subprocess.Popen([daemon, "chat-tools", "--socket", socket], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
def call(n, method, **params):
    tools.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params}) + "\n"); tools.stdin.flush()
    while (said := json.loads(tools.stdout.readline())).get("id") != n: pass
    return said
call(1, "initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "scene", "version": "1"})
name = os.path.basename(file)
began = time.time()
said = call(2, "tools/call", name="ask_user", arguments={"title": "The room", "body": f"Is this the room?\n\n![The room]({name})",
    "buttons": ["Yes", "No"], "pictures": [{"name": name, "path": file}]})
got = said.get("result") or said
print(f"ask: raised in {(time.time() - began) * 1000:.0f} ms, error {bool(got.get('isError'))}:", " ".join(c.get("text", "") for c in got.get("content", []))[:200].replace("\n", " "))
tools.stdin.close(); tools.wait()
print(f"ask: the tool's own memory at most {resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss // (1 << 20 if sys.platform == 'darwin' else 1 << 10)} MB")
P
    )
fi
args=(--size "${SIZE:-1100x700}" --cwd "$box/studio/home" --scene "$([ -n "${ASK:-}" ] && echo ask-file:shown || echo "send-file:$to:$file")")
[ -n "${DARK:-}" ] && args+=(--dark) || args+=(--light)
[ -n "${SHOTS:-}" ] && mkdir -p "$SHOTS" && SHOTS=$(cd "$SHOTS" && pwd)
(cd "$box" && as studio BAUDE_SSH=false BAUDE_SCENE_SENT="$box/sent" ${CANCEL:+BAUDE_SCENE_CANCEL=1} ${SHOTS:+BAUDE_SCENE_SHOTS="$SHOTS"} \
    "$app" "${args[@]}") >"$box/app.log" 2>&1 </dev/null & ui=$!; pids+=("$ui")
rss() { ps -o rss= -p "$1" 2>/dev/null | tr -d ' '; }
most=(0 0 0) first=()
while kill -0 "$ui" 2>/dev/null; do
    # (each is the subshell's own: it execs)
    now=("$(rss "$ui")" "$(rss "$studio")" "$(rss "$desk")")
    [ ${#first[@]} = 0 ] && grep -q "chat open" "$box/app.log" && first=("${now[@]}")
    for i in 0 1 2; do [ "${now[i]:-0}" -gt "${most[i]}" ] && most[i]=${now[i]}; done
    if [ -n "${CUT:-}" ] && grep -q "attached:" "$box/app.log"; then
        (sleep 3; touch "$box/sent.cut" "$box/back.cut"; echo "attach: link cut" >>"$box/app.log"; sleep "$CUT"; rm -f "$box/sent.cut" "$box/back.cut"; echo "attach: link back" >>"$box/app.log") &
        CUT=
    fi
    grep -qE "attach done|never came|panicked" "$box/app.log" && break
    sleep 0.2
done
mb() { echo "$((${1:-0} / 1024))"; }
echo "$(basename "$file") ($(wc -c <"$file" | tr -d ' ') bytes) to $to at $rate bytes a second"
grep -E "^attach|panicked" "$box/app.log" || tail -5 "$box/app.log" "$box/studio.log"
echo "memory, MB before and at most: app $(mb "${first[0]:-0}") $(mb "${most[0]}"), Studio's daemon $(mb "${first[1]:-0}") $(mb "${most[1]}"), Desk's $(mb "${first[2]:-0}") $(mb "${most[2]}")"
if [ -n "${ASK:-}" ]; then
    # (its host's copy; a video's drawn from a looping GIF of its first 20 s, a picture from its own bytes)
    asks=$box/$(echo "$to" | tr 'A-Z' 'a-z')/server/inbox/pictures
    find "$asks" -type f -print0 | xargs -0 -n1 cmp -s "$file" && echo "ask: its host has the same file"
    echo "ask: $(cat "$box/back" 2>/dev/null || echo 0) bytes came over the link; $(ls "$box/$(echo "$to" | tr 'A-Z' 'a-z')/server/incoming" 2>/dev/null | wc -l | tr -d ' ') copies left behind"
    drawn=$(find "$box/studio" -name "$(basename "$file")*" -size +0 | head -3); echo "$drawn" | sed "s|$box/||"
    [ -n "$drawn" ] && ! grep -q "never came" "$box/app.log" && echo "attach passed" && exit 0
    echo "attach FAILED"; exit 1
fi
"$python" - "$file" "$box/$(echo "$to" | tr 'A-Z' 'a-z')/fake.log" "$box/$(echo "$to" | tr 'A-Z' 'a-z')" <<'P'
import hashlib, json, os, re, sys
file, log, host = sys.argv[1:]
def sha(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        while part := f.read(1 << 20): h.update(part)
    return h.hexdigest()
said = [json.loads(l) for l in open(log, errors="replace") if l.startswith('{"') and "What's in this room" in l]
if not said: sys.exit("agent: given nothing")
content = said[-1]["message"]["content"]
blocks = [{"type": "text", "text": content}] if isinstance(content, str) else content
text = "\n".join(b.get("text", "") for b in blocks if b["type"] == "text")
print("agent: given", [b["type"] for b in blocks], repr(text.replace(os.path.dirname(host), "…")))
same = False
for path in re.findall(r"/[^\s()<>\]]+", text):
    there = os.path.realpath(path).startswith(os.path.realpath(host) + "/")
    if not os.path.isfile(path): print(f"agent: no file at {os.path.basename(path)}"); continue
    same = there and os.path.getsize(path) == os.path.getsize(file) and sha(path) == sha(file)
    print(f"agent: {os.path.basename(path)}: {'on its own host' if there else 'NOT on its host: on the sender only'}, {os.path.getsize(path)} bytes, sha256 {'the same' if sha(path) == sha(file) else 'DIFFERENT'}, mode {os.stat(path).st_mode & 0o777:o}")
    if same: break
print("attach", "passed" if same else "FAILED")
sys.exit(not same)
P
