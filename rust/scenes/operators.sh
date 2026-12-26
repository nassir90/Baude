#!/usr/bin/env bash
# Baude with more than one person using it: three made-up operators, Ada (you), Sam and Mina, each with a daemon of
# their own ("Studio", "Desk", "Loft"), Sam and Mina invited to Ada's, and a machine nobody's claimed ("Attic"), linked
# to Ada's by a stand-in for ssh; what each does on the others' machines done from their own (client-core's example at-app: an app with no
# window). The pages are Ada's desktop, drawn offscreen. No ssh, no agent (the fake claude), nothing of yours read;
# only the processes it starts are stopped.
#
#   rust/scenes/operators.sh OUT [SHOT …]     all of them, or some: chat read ask share access changes try invite
#                                             operator usage mesh hosts; MODES="light dark"
#   rust/scenes/operators.sh OUT press        no pictures: what people do pressed in their real apps, each result asked
#                                             of the daemons (operators_press.py; ONLY="1 4": those parts of it)
#
# Needs cargo build -p baude-daemon -p baude-testkit, -p client-core --example at-app and -p frontend-gpui --features
# snapshot (macOS: and runtime-shaders).
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}/debug
app=${BAUDE_GPUI_BIN:-$target/frontend-gpui} daemon=${BAUDE_DAEMON_BIN:-$target/baude-daemon}
mkdir -p "${1:?a folder for the pictures}"; out=$(cd "$1" && pwd); shift
shots=("$@"); [ $# -gt 0 ] || shots=(chat read ask share access changes try invite operator usage mesh hosts)

box=$(mktemp -d /tmp/ops.XXXXXX); pids=()
cleanup() {
    for p in ${pids[@]+"${pids[@]}"}; do kill "$p" 2>/dev/null; done; sleep 0.5
    for p in ${pids[@]+"${pids[@]}"}; do kill -9 "$p" 2>/dev/null; done; wait 2>/dev/null
    if [ -n "${KEEP:-}" ]; then echo "kept: $box"; else rm -rf "$box"; fi
}
trap cleanup EXIT

hosts=(studio desk loft attic)
echo 192.0.2.1 >"$box/network"
cat >"$box/ssh" <<S
#!/bin/sh
while [ "\$1" != -- ]; do shift; done
[ -S "$box/\$2/run/host.sock" ] || { echo "ssh: connect to host \$2 port 22: Connection refused" >&2; exit 255; }
BAUDE_RUNTIME_DIR="$box/\$2/run" exec "$daemon" connect
S
chmod 700 "$box/ssh"
answers=$("$target/seed-scenes" --answers "$root/scenes/operators.json")
as() {  # HOST NAME=VALUE… COMMAND…
    local h=$box/$1; shift
    exec env -i PATH=/usr/bin:/bin ${DISPLAY:+DISPLAY="$DISPLAY"} HOME="$h/home" XDG_CONFIG_HOME="$h/config" \
        XDG_DATA_HOME="$h/data" XDG_STATE_HOME="$h/state" XDG_CACHE_HOME="$h/cache" XDG_RUNTIME_DIR="$h/xrun" \
        BAUDE_RUNTIME_DIR="$h/run" CLAUDE_CONFIG_DIR="$h/claude" BAUDE_LAUNCHERS="$h/apps" BAUDE_BINS="$h/bin" \
        KUBECONFIG="$h/none" DOCKER_HOST="unix://$h/none.sock" BAUDE_CLAUDE="$target/fake-claude" \
        FAKE_CLAUDE_LOG="$h/fake.log" FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1 FAKE_ANSWERS="$answers" \
        BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1 \
        BAUDE_NETWORK_FILE="$box/network" "$@"
}
named() { case $1 in studio) echo Studio ;; desk) echo Desk ;; loft) echo Loft ;; attic) echo Attic ;; shed) echo Shed ;; esac; }
# (one more, whom nobody knows, for press: Noor's, joined by an invitation)
case " ${shots[*]} " in *" press "*) hosts+=(shed) ;; esac
for h in "${hosts[@]}"; do
    mkdir -p "$box/$h"/{home,config,data,state,cache,claude}; mkdir -m 700 "$box/$h"/{run,xrun,server}
done
# (only the one nobody's claimed is linked over ssh: a machine linked so has Host Write, its user having a shell there)
echo '{"links":[{"where":{"via":"ssh","dest":"attic"}}]}' >"$box/studio/server/links.json"
serve() {
    local address=127.0.0.1; [ "$1" = attic ] && address=off
    as "$1" BAUDE_SSH="$box/ssh" BAUDE_MESH_ADDRESS=$address "$daemon" serve --mesh --no-menu-bar --name "$(named "$1")" --group scenes --state "$box/$1/server" \
        --socket "$box/$1/run/host.sock" --exit-after-hours 0
}
for h in "${hosts[@]:1}" studio; do
    serve "$h" >"$box/$h.log" 2>&1 </dev/null & pids+=("$!")
    for _ in $(seq 300); do [ -S "$box/$h/run/host.sock" ] && break; sleep 0.1; done
done

# What a person does from their own machine: at-app's lines (HOST {"op": …}), their answers said.
at() { local h=$1; shift; (printf '%s\n' "$@" | as "$h" BAUDE_SSH="$box/ssh" "$target/examples/at-app") 2>>"$box/at-$h.log" | tee -a "$box/at-$h.log"; }
field() { sed -nE 's/.*"'"$1"'":"([^"]+)".*/\1/p' | head -1; }

# A picture drawn here (nobody's): COLOUR SHAPE (sun, hills) to a PNG in base64.
face() {
    /usr/bin/python3 -I - "$1" "$2" <<'P'
import base64, struct, sys, zlib
top, shape, n = bytes.fromhex(sys.argv[1]), sys.argv[2], 128
light = lambda c, k: bytes(round(v + (255 - v) * k) for v in c)
def at(x, y):
    dx, dy = (x - 64) / 64, (y - 64) / 64
    if shape == "sun":
        if dx * dx + (dy + .1) ** 2 < .2: return light(top, .85)
        return light(top, .35) if dy > .45 + .1 * dx else top
    if dy > .5 - .9 * abs(dx + .35) * (dx < .2) - .2: return light(top, .7)
    if dy > .1 + .8 * abs(dx - .45): return light(top, .4)
    return top
rows = b"".join(b"\0" + b"".join(at(x, y) for x in range(n)) for y in range(n))
part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
print(base64.b64encode(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 2, 0, 0, 0))
      + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b"")).decode())
P
}
ada=$(at studio 'Studio {"op":"operator_set","name":"Ada","color":"#257DE0","picture":"'"$(face 257DE0 sun)"'"}' | field id)
sam=$(at desk 'Desk {"op":"operator_set","name":"Sam","color":"#F47230","picture":"'"$(face F47230 hills)"'"}' | field id)
mina=$(at loft 'Loft {"op":"operator_set","name":"Mina","color":"#00B894"}' | field id)
echo "Ada $ada, Sam $sam, Mina $mina"
# (Sam and Mina invited to Ada's machine, each with a level there)
invited() { at studio 'Studio {"op":"operator_invite","level":"'"$1"'"}' | field code; }
at desk 'Desk {"op":"operator_join","code":"'"$(invited host_read)"'"}' >/dev/null
at loft 'Loft {"op":"operator_join","code":"'"$(invited baude_read)"'"}' >/dev/null
at studio Desk Loft
# (then each says what the others may do on theirs)
at studio 'Studio {"op":"access_set","who":"operator:'"$sam"'","level":"baude_write"}' >/dev/null
at desk 'Desk {"op":"access_set","who":"operator:'"$ada"'","level":"baude_write"}' 'Desk {"op":"access_set","who":"operator:'"$mina"'","level":"baude_read"}' >/dev/null
at loft 'Loft {"op":"access_set","who":"operator:'"$ada"'","level":"baude_read"}' >/dev/null

# What's been used on each machine these two months, and this last hour (made up): its telemetry's own files.
spent() {  # HOST OPERATOR=TOKENS_A_TURN…
    /usr/bin/python3 -I - "$box/$1/server/telemetry/events" "$@" <<'P'
import datetime, json, os, random, sys, time
folder, host, *who = sys.argv[1:]
os.makedirs(folder, exist_ok=True)
now, r = time.time(), random.Random(host)
def turn(at, operator, tokens, seconds, n):
    day = datetime.date.fromtimestamp(at).isoformat()
    row = {"at": round(at, 3), "app": "host", "kind": "turn_ended", "host": host, "session": "past", "turn": f"{host}-{n}", "operator": operator,
           "model": "claude-opus-5-6", "seconds": round(seconds, 1), "tokens_input": int(tokens * .7), "tokens_out": int(tokens * .3)}
    open(f"{folder}/{day}.jsonl", "a").write(json.dumps(row) + "\n")
n = 0
for operator, each in (w.split("=") for w in who):
    each = float(each)
    for day in range(60, 0, -1):
        if datetime.date.fromtimestamp(now - day * 86400).weekday() > 4 and r.random() < .7: continue
        for _ in range(r.randint(2, 7)):
            n += 1; turn(now - day * 86400 + r.uniform(-9000, 9000), operator, each * r.uniform(.4, 2), r.uniform(60, 900), n)
    at = now - 3500
    while at < now - 60:
        seconds = r.uniform(60, 420); at += seconds
        if at < now: n += 1; turn(at, operator, each * seconds / 400 * r.uniform(.5, 1.5), seconds, n)
        at += r.uniform(30, 700)
P
}
spent studio "$ada=42000" "$sam=16000"; spent desk "$sam=38000" "$ada=9000"; spent loft "$mina=21000"

# Each one's chats, started on their own machine.
seed() { (as "$1" "$target/seed-scenes" "$box/$1/run/host.sock" "$box/$1.json") 2>>"$box/seed-$1.log" || cat "$box/seed-$1.log" >&2; }
for h in studio desk loft; do /usr/bin/python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(json.dumps({"folders": d["folders"], "chats": d["hosts"][sys.argv[2]], "answers": {}}))' "$root/scenes/operators.json" "$h" >"$box/$h.json"; done
ids=$(seed studio); desk_ids=$(seed desk); loft_ids=$(seed loft)
id() { sed -E 's/.*"'"$1"'":"([^"]+)".*/\1/' <<<"$ids $desk_ids $loft_ids"; }
plan=$(id plan) rota=$(id rota) notes=$(id notes)
at studio 'Studio {"op":"access_set","session":"'"$plan"'","who":"operator:'"$sam"'","share":"write"}' \
    'Studio {"op":"access_set","session":"'"$plan"'","who":"operator:'"$mina"'","share":"write"}' >/dev/null
at desk 'Desk {"op":"access_set","session":"'"$rota"'","who":"operator:'"$ada"'","share":"ask"}' >/dev/null
# (Sam and Mina in Ada's chat: a message each, then Ada's again)
say() { printf '%s {"op":"input","session":"%s","msg":{"type":"user","uuid":"%s","message":{"role":"user","content":"%s"}}}' "$1" "$2" "$(uuidgen | tr A-F a-f)" "$3"; }
at desk "$(say Studio "$plan" "Can the greenhouse go on the south wall instead?")" "wait 6" >/dev/null
at loft "$(say Studio "$plan" "What would that do to the budget?")" "wait 6" >/dev/null
at studio "$(say Studio "$plan" "Go with the south wall")" "wait 6" >/dev/null
if [[ " ${shots[*]} " == *" press "* ]]; then
    # (as, for a program of its own: HOST NAME=VALUE… COMMAND…)
    { echo '#!/usr/bin/env bash'; declare -p box target answers; declare -f as; echo 'as "$@"'; } >"$box/in"; chmod 700 "$box/in"
    face 6C5CE7 hills | base64 -D >"$box/new.png" 2>/dev/null || face 6C5CE7 hills | base64 -d >"$box/new.png"
    /usr/bin/python3 -I "$root/scenes/operators_press.py" "$(/usr/bin/python3 -I -c 'import json, sys; print(json.dumps(dict(a.split("=", 1) for a in sys.argv[1:])))' \
        box="$box" out="$out" app="$app" at_app="$target/examples/at-app" picture="$box/new.png" ada="$ada" sam="$sam" mina="$mina" \
        plan="$plan" rota="$rota" notes="$notes" seeds="$(id seeds)")"
    pressed=$?; rest=(); for s in "${shots[@]}"; do [ "$s" = press ] || rest+=("$s"); done
    [ ${#rest[@]} -gt 0 ] || exit $pressed
    shots=("${rest[@]}")
fi
# (both of them in it while the pictures are drawn, Sam typing)
in_it() {  # HOST TYPING
    local n=0
    while sleep 2 && [ $((n += 1)) -lt 900 ]; do echo 'Studio {"op":"presence_set","session":"'"$plan"'"'"$2"'}'; done | \
        as "$1" BAUDE_SSH="$box/ssh" "$target/examples/at-app" >>"$box/at-$1.log" 2>&1
}
in_it desk ',"typing":true' & pids+=("$!")
in_it loft '' & pids+=("$!")

shot() {  # NAME MODE the app's own flags
    local name=$1 mode=$2; shift 2
    (cd "$box" && as studio BAUDE_SSH="$box/ssh" "$app" "--$mode" --size "${SIZE:-1250x800}" --cwd "$box/studio/home/garden" \
        --snapshot "$out/operators-$name-$mode.png" "$@") >"$box/$name-$mode.log" 2>&1 </dev/null & local ui=$!; pids+=("$ui")
    for _ in $(seq $((${SHOT_S:-120} * 2))); do kill -0 "$ui" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$ui" 2>/dev/null && { kill -9 "$ui"; echo "$name $mode: took longer than ${SHOT_S:-120} s"; }
    wait "$ui" 2>/dev/null || { echo "$name $mode failed:"; tail -5 "$box/$name-$mode.log"; }
    [ -f "$out/operators-$name-$mode.png" ] && echo "drew $name $mode"
}
settle="wait:${WAIT:-6000}"
for mode in ${MODES:-light dark}; do
    for one in "${shots[@]}"; do
        case $one in
            chat) shot "$one" "$mode" --session "$plan" --scene "$settle" ;;
            # (Mina's, only to read; Sam's, to ask about)
            read) shot read "$mode" --session "$notes" --scene "$settle" ;;
            ask) shot ask "$mode" --session "$rota" --scene "$settle" ;;
            share) shot share "$mode" --session "$plan" --open "share:$plan" --scene "$settle" ;;
            access) shot access "$mode" --session "$plan" --open settings:access --scene "$settle" ;;
            try) shot try "$mode" --session "$plan" --open "access-try:$sam:host_write" --scene "$settle" ;;
            # (the whole page: its history under the profiles, each change with who made it and Undo)
            changes) SIZE=1250x1240 shot changes "$mode" --session "$plan" --open settings:access --scene "$settle" ;;
            invite) shot invite "$mode" --session "$plan" --open invite:baude_read --scene "$settle" ;;
            # (where Ada may start one: not on Mina's)
            hosts) shot hosts "$mode" --session "$plan" --open new-hosts --scene "$settle" ;;
            operator) shot operator "$mode" --session "$plan" --open settings:operator --scene "$settle" ;;
            usage) shot usage "$mode" --session "$plan" --open settings:usage --scene "$settle" ;;
            mesh) shot mesh "$mode" --session "$plan" --open mesh --scene "$settle" ;;
            *) echo "no shot $one" ;;
        esac
    done
done
