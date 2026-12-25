# Pull requests' links in a chat as their pills, in each app that draws replies. Run from rust/ with the snapshot-enabled
# apps, the daemon and baude-testkit built (on Linux under xvfb-run): bash frontend-gpui/tests/pull-links.sh TARGET/debug PICTURES [case…]
# A web address's right-click menu (link*: in a reply; link-picked: its Open in Internal Browser picked, which a picture run
# refuses and says; record-link*: in Record's chat; note-link*: in a note): AT=X:Y where it is, PICK=X:Y the item.
# Everything runs in a sandbox of its own, with a stand-in for gh that lists made-up pull requests.
set -eu
bin=$1 out=$2
shift 2
mkdir -p "$out"
if test -z "${PULLS_CASE:-}"; then
    test $# -gt 0 || set -- light dark signal signal-dark menu narrow record record-dark link link-dark link-picked record-link record-link-dark note-link note-link-dark note-link-picked
    printf '%s\n' "$@" | xargs -P3 -I{} env PULLS_CASE={} bash "$0" "$bin" "$out"
    exit
fi
case=$PULLS_CASE
sandbox=$(mktemp -d /tmp/pulls.XXXXXX)
sandbox=$(cd "$sandbox" && pwd -P)
host=
trap 'test -z "$host" || kill "$host" 2>/dev/null; wait 2>/dev/null; python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)" "$sandbox"' EXIT
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
# (on Linux: on the display it's given, not a Wayland session's, and GTK's file service not mounted in the sandbox)
unset WAYLAND_DISPLAY
export GVFS_DISABLE_FUSE=1
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1
export BAUDE_CLAUDE=$PWD/$bin/fake-claude FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1
export RECORD_DATA=$sandbox/records BAUDE_GH=$sandbox/gh GIT_CONFIG_GLOBAL=/dev/null
test "$HOME" = "$sandbox/home" || exit 1
mkdir -p "$HOME/projects" "$RECORD_DATA" "$XDG_CONFIG_HOME/baude" "$XDG_DATA_HOME" "$XDG_STATE_HOME/baude/run" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR" "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
echo "{}" > "$XDG_CONFIG_HOME/baude/settings.json"
python3 - "$case" "$sandbox/fixture.json" <<'PY'
from pathlib import Path
import json, os, sqlite3, subprocess, sys
case, fixture = sys.argv[1:]
project = Path.home() / "projects/trail"
(project / ".baude").mkdir(parents=True)
subprocess.run(["git", "init", "-q", project], check=True)
subprocess.run(["git", "-C", project, "remote", "add", "origin", "https://github.com/acme/trail.git"], check=True)
page = "https://github.com/%s/pull/%d"
def pull(n, title, state="OPEN", draft=False, review="", repo="acme/trail"):
    return dict(number=n, title=title, state=state, isDraft=draft, reviewDecision=review, headRefName=f"b{n}",
                isCrossRepository=False, url=page % (repo, n))
known = {
    "acme/trail": [pull(12, "Weekly totals"), pull(14, "Map tiles kept", draft=True), pull(15, "Station names", review="CHANGES_REQUESTED"),
                   pull(9, "Rain gauge reader", "MERGED"), pull(7, "Old importer", "CLOSED")],
    "acme/maps": [pull(204, "Contour lines", "MERGED", repo="acme/maps")],
}
Path(os.environ["BAUDE_GH"]).write_text(f"""#!/usr/bin/env python3
import json, sys
known = {known!r}
a = sys.argv[1:]
if a[:2] == ["pr", "list"]:
    print(json.dumps(known.get(a[a.index("--repo") + 1], [])))
elif a[:1] == ["auth"]:
    print("Logged in to github.com")
else:
    sys.exit(1)
""")
os.chmod(os.environ["BAUDE_GH"], 0o755)
signal = "\n\nThe reader is in `stations.py`; PR #12 and acme/trail#9 changed it." if case.startswith(("signal", "record")) else ""
reply = f"""## Where the weekly totals stand (#12)

The totals are in {page % ("acme/trail", 12)}, and the map tiles in [PR #14]({page % ("acme/trail", 14)}) are still a draft. Station names in [#15]({page % ("acme/trail", 15)}) need a change first.

- #9 is in, so the old importer ([#7]({page % ("acme/trail", 7)})) was closed.
- The contour lines came with [the maps repository's **#204**]({page % ("acme/maps", 204)}).
- One nobody can read yet: {page % ("acme/hidden", 3)}.
- #40 is an issue, and `#12` in code stays as it's written.

| Change | Pull request |
| --- | --- |
| Weekly totals | {page % ("acme/trail", 12)} |
| Rain gauge reader | [#9]({page % ("acme/trail", 9)}) |{signal}"""
if "link" in case:
    reply = "The map is at https://example.com/trail/map, and [the station list](https://example.com/stations) has each gauge's place."
    signal = ""
if signal:
    (project / "stations.py").write_text("north = 12\n")
    schema = Path("client-core/src/side_panel/signal/glossary.rs").read_text().split('pub const SCHEMA: &str = "')[1].split('";')[0]
    db = sqlite3.connect(project / ".baude/signal.db")
    db.executescript(schema)
    db.execute("INSERT INTO entity (id,kind,canonical,status) VALUES (1,'file','stations.py','resolved')")
    db.execute("INSERT INTO alias (surface,entity_id) VALUES ('stations.py',1)")
    db.execute("INSERT INTO location (entity_id,role,path,line) VALUES (1,'definition','stations.py',1)")
    for i, (name, repo, n, state) in enumerate([("PR #12", "acme/trail", 12, "OPEN"), ("acme/trail#9", "acme/trail", 9, "MERGED")], 2):
        data = dict(number=n, repo=repo, url=page % (repo, n), state=state)
        db.execute("INSERT INTO entity (id,kind,canonical,status,data) VALUES (?,'pr',?,'resolved',?)", (i, f"{repo}#{n}", json.dumps(data)))
        db.execute("INSERT INTO alias (surface,entity_id) VALUES (?,?)", (name, i))
    db.commit()
asked = "Where do the weekly totals stand?"
chat = dict(key="totals", folder="trail", title="Weekly totals", prompts=[asked])
def said(role, text, n):
    content = text if role == "user" else [{"type": "text", "text": text}]
    return json.dumps(dict(type=role, uuid=f"m{n}", cwd=str(project), message=dict(role=role, id=f"m{n}", content=content))) + "\n"
(project / "chat.jsonl").write_text(said("user", asked, 1) + said("assistant", reply, 2))
record = dict(id="log", name="Field notes", pages=dict(Home="# Notes\n\nThe map is at https://example.com/trail/map, and [the station list](https://example.com/stations) has each gauge's place.\n" if case.startswith("note") else "# Notes\n"), page="Home", open=["Home"])
Path(os.environ["RECORD_DATA"], "records.json").write_text(json.dumps(dict(records=[record], notes="markdown", open="log")))
Path(fixture).write_text(json.dumps(dict(folders=dict(trail="projects/trail"), chats=[chat], answers={asked: reply})))
PY
seed=$bin/seed-scenes socket=$BAUDE_RUNTIME_DIR/host.sock
FAKE_ANSWERS=$("$seed" --answers "$sandbox/fixture.json")
export FAKE_ANSWERS
"$bin/baude-daemon" serve --no-menu-bar --name studio --state "$sandbox/server" --socket "$socket" --exit-after-hours 0 \
    >"$sandbox/host.log" 2>&1 </dev/null &
host=$!
for _ in $(seq 100); do test -S "$socket" && break; sleep 0.1; done
draw() {
    "$@" >"$sandbox/check.log" 2>&1 || { tail -20 "$sandbox/check.log" "$sandbox/host.log"; exit 1; }
    cp "$sandbox/check.png" "$out/$case.png"
    cp "$sandbox/check.log" "$out/$case.log"
    echo "$case: drawn"
}
# (Record too: a host reads GitHub only for folders its chats are in)
id=$("$seed" "$socket" "$sandbox/fixture.json" | sed -E 's/.*"totals":"([^"]+)".*/\1/')
case $case in note-link*) at=350:223 ;; record-link*) at=450:156 ;; *) at=460:113 ;; esac
case $case in note-link-picked) pick=400:252 ;; link-picked) pick=540:166 ;; *) pick= ;; esac
: "${PICK:=$pick}"
case $case in *link*) export BAUDE_POINTER="right@${AT:-$at} up wait=500${PICK:+ left@$PICK up wait=1500}" ;; esac
case $case in
    note*)
        theme=light
        case $case in *dark) theme=dark ;; esac
        draw "$bin/record-gpui" --snapshot "$sandbox/check.png" --size 1000x500 --scene "$theme" --scene right-shut --scene wait:3000
        exit
        ;;
    record*)
        theme=light
        case $case in *dark) theme=dark ;; esac
        draw "$bin/record-gpui" --chat "$HOME/projects/trail/chat.jsonl" --snapshot "$sandbox/check.png" --size 1100x860 \
            --scene "$theme" --scene right-shut --scene wait:6000
        exit
        ;;
esac
set -- --session "$id" --snapshot "$sandbox/check.png"
case $case in *dark) set -- "$@" --dark ;; *) set -- "$@" --light ;; esac
case $case in
    signal*) set -- "$@" --scene signal-on --scene signal-reader:off ;;
    menu) set -- "$@" --scene "linked-menu:https://github.com/acme/trail/pull/12" ;;
esac
case $case in narrow) set -- "$@" --size 620x900 ;; *) set -- "$@" --size 1100x800 ;; esac
draw "$bin/frontend-gpui" "$@" --scene wait:6000
