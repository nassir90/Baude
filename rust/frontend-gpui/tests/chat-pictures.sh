# A chat's pictures: a Read's path and the line over a reply's pictures as links that open them, and the large view with
# the file a picture came from in place of the smaller copy the chat was sent. Run from rust/ on macOS with the
# snapshot-enabled apps, the daemon and baude-testkit built: bash frontend-gpui/tests/chat-pictures.sh TARGET/debug PICTURES [case…]
# Everything runs in a sandbox of its own; the pictures are drawn here.
set -eu
bin=$1 out=$2
shift 2
mkdir -p "$out"
if test -z "${CHAT_PICTURES_CASE:-}"; then
    test $# -gt 0 || set -- light dark menu fitted zoomed zoomed-dark narrow record record-dark record-large record-large-dark record-next record-closed record-tabbed record-menu record-view record-gone
    printf '%s\n' "$@" | xargs -P3 -I{} env CHAT_PICTURES_CASE={} bash "$0" "$bin" "$out"
    exit
fi
case=$CHAT_PICTURES_CASE
sandbox=$(mktemp -d /private/tmp/chat-pictures.XXXXXX)
host=
trap 'test -z "$host" || kill "$host" 2>/dev/null; wait 2>/dev/null; python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)" "$sandbox"' EXIT
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1 BAUDE_LIGHTBOX_FLY_MS=0
export RECORD_DATA=$sandbox/records BAUDE_GH= GIT_CONFIG_GLOBAL=/dev/null
test "$HOME" = "$sandbox/home" || exit 1
case $bin in /*) ;; *) bin=$PWD/$bin ;; esac
export BAUDE_CLAUDE=$bin/fake-claude FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1
trail=$HOME/projects/trail
mkdir -p "$trail/charts" "$RECORD_DATA" "$XDG_CONFIG_HOME/baude" "$XDG_DATA_HOME" "$XDG_STATE_HOME/baude/run" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR" "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
echo "{}" > "$XDG_CONFIG_HOME/baude/settings.json"
python3 - "$trail" "$sandbox/fixture.json" <<'PY'
import json, os, random, sys
from pathlib import Path
trail, fixture = Path(sys.argv[1]), Path(sys.argv[2])
names = "Weir,Old mill,Kiln Lane,Ford,Lock,Heron Pool,Beech Wood,Chapel,Quarry,Long Meadow,Orchard,Ferry Steps".split(",")
def drawn(name, w, h, red, small, title):
    r, tall = random.Random(3), 1600 * h / w
    o = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 1600 {tall:.0f}"><rect width="1600" height="1100" fill="#eef1e6"/>']
    for i in range(11):
        o.append(f'<path d="M0 {60+i*95} C 400 {i*95-60+r.random()*120} 900 {i*95+140*r.random()} 1600 {i*90+r.random()*160}" stroke="#c9d3b4" stroke-width="2" fill="none"/>')
    o.append(f'<path d="M-10 {tall*.75} C 350 {tall*.35} 700 {tall*.95} 1000 {tall*.5} S 1400 {tall*.35} 1610 {tall*.2}" stroke="#7fb2d6" stroke-width="26" fill="none"/>')
    for i, n in enumerate(names):
        x, y = 110 + i % 4 * 390 + r.random() * 120, 130 + i // 4 * (tall - 200) / 3 + r.random() * 110
        o.append(f'<circle cx="{x:.0f}" cy="{y:.0f}" r="13" fill="{"#c83c3c" if i in red else "#3a7d44"}" stroke="white" stroke-width="4"/>')
        o.append(f'<text x="{x+22:.0f}" y="{y+3:.0f}" font-family="Helvetica" font-size="22" fill="#26332a">{n}</text>')
        if small:
            o.append(f'<text x="{x+22:.0f}" y="{y+20:.0f}" font-family="Helvetica" font-size="10" fill="#56635a">gauge {100+i*7} · read every {r.choice([15, 30, 60])} min · {r.randint(12, 88)} mm this week</text>')
    o.append(f'<text x="40" y="60" font-family="Helvetica" font-weight="bold" font-size="34" fill="#26332a">{title}</text></svg>')
    (trail / "charts" / name).write_text("\n".join(o))
drawn("stations.svg", 3200, 2000, {0, 4, 8}, True, "Stations")
drawn("river.svg", 1600, 900, {0, 4, 8}, False, "Stations by the river")
drawn("spring.svg", 1200, 700, {0, 2, 4, 8, 10}, False, "Last spring")
asked = "Which stations still need a gauge?"
reply = f"Three of them, in red here:\n\n![Stations by the river]({trail}/charts/river.png)\n\nLast spring there were five, as the project's page has it:\n\n![Last spring](https://trail.invalid/spring.png)\n\nI'd start with the one by the weir."
def said(role, text, n):
    content = text if role == "user" else [{"type": "text", "text": text}]
    return json.dumps(dict(type=role, uuid=f"m{n}", cwd=str(trail), message=dict(role=role, id=f"m{n}", content=content))) + "\n"
(trail / "chat.jsonl").write_text(said("user", asked, 1) + said("assistant", reply, 2))
record = dict(id="log", name="Field notes", pages=dict(Home="# Notes\n"), page="Home", open=["Home"])
Path(os.environ["RECORD_DATA"], "records.json").write_text(json.dumps(dict(records=[record], notes="markdown", open="log")))
chat = dict(key="gauges", folder="trail", title="Gauges", prompts=[asked])
fixture.write_text(json.dumps(dict(folders=dict(trail="projects/trail"), chats=[chat], answers={asked: "Three."})))
PY
for n in stations river spring; do sips -s format png "$trail/charts/$n.svg" --out "$trail/charts/$n.png" >/dev/null; done
# (the copy a chat's sent: as large as the model takes)
sips -Z 1000 "$trail/charts/stations.png" --out "$trail/charts/stations-sent.png" >/dev/null
export BAUDE_SCENE_WEB=$trail/charts
seed=$bin/seed-scenes socket=$BAUDE_RUNTIME_DIR/host.sock
FAKE_ANSWERS=$("$seed" --answers "$sandbox/fixture.json")
export FAKE_ANSWERS
"$bin/baude-daemon" serve --no-menu-bar --name studio --state "$sandbox/server" --socket "$socket" --exit-after-hours 0 \
    >"$sandbox/host.log" 2>&1 </dev/null &
host=$!
for _ in $(seq 100); do test -S "$socket" && break; sleep 0.1; done
cd "$trail"
draw() {
    "$@" >"$sandbox/check.log" 2>&1 || { tail -20 "$sandbox/check.log" "$sandbox/host.log"; exit 1; }
    cp "$sandbox/check.png" "$out/$case.png"
    cp "$sandbox/check.log" "$out/$case.log"
    echo "$case: drawn"
}
case $case in
    record*)
        theme=light
        case $case in *dark) theme=dark ;; esac
        # (the river's picture clicked; → to the web's; Esc, back in the chat)
        open="left@${RECORD_PICTURE:-400:400} up wait=1500"
        case $case in
            record-large*) export BAUDE_POINTER="$open" ;;
            record-next) export BAUDE_POINTER="$open key=right wait=1500" ;;
            record-menu) export BAUDE_POINTER="right@400:400 up wait=500" ;;
            # (Tab, then Esc: still the picture's)
            record-tabbed) export BAUDE_POINTER="$open key=tab key=tab wait=300 key=escape wait=500" ;;
            record-view) export BAUDE_POINTER="right@400:400 up wait=500 left@424:420 up wait=1500" ;;
            # (its file deleted since it was drawn)
            record-gone) (sleep 9; mv "$trail/charts/river.png" "$trail/charts/away.png") & export BAUDE_POINTER="wait=8000 $open" ;;
            record-closed) export BAUDE_POINTER="$open key=escape wait=500" ;;
        esac
        draw "$bin/record-gpui" --chat "$trail/chat.jsonl" --snapshot "$sandbox/check.png" --size 1100x1200 \
            --scene "$theme" --scene right-shut --scene wait:5000
        exit
        ;;
esac
id=$("$seed" "$socket" "$sandbox/fixture.json" | sed -E 's/.*"gauges":"([^"]+)".*/\1/')
set -- --session "$id" --snapshot "$sandbox/check.png" --scene pictures
case $case in *dark) set -- "$@" --dark ;; *) set -- "$@" --light ;; esac
case $case in
    menu) set -- "$@" --scene linked-picture-menu:https://trail.invalid/spring.png ;;
    fitted) set -- "$@" --scene lightbox:1 ;;
    zoomed*) set -- "$@" --scene lightbox:4 ;;
esac
case $case in menu) set -- "$@" --size 1100x1200 ;; narrow) set -- "$@" --size 620x1200 ;; fitted | zoomed*) set -- "$@" --size 1100x800 ;; *) set -- "$@" --size 1100x1500 ;; esac
draw "$bin/frontend-gpui" "$@" --scene wait:5000
