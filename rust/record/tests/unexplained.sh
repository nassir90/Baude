# The nouns nothing introduced, in red in a chat read in Record. Run from the checkout root with the snapshot-enabled
# record-gpui; the pictures go to a second argument's folder, if there's one.
set -eu
if test -z "${NOUNS_CASE:-}"; then
    # (each case its own sandbox and window, three at a time)
    printf '%s\n' plain dark linked linked-dark notes later written | NOUNS_CASES=1 xargs -P3 -I{} env NOUNS_CASE={} bash "$0" "$@"
    exit 0
fi
case=$NOUNS_CASE
sandbox=$(mktemp -d "${TMPDIR:-/tmp}/nouns.XXXXXX")
trap 'python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)" "$sandbox"' EXIT
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1
# (on Linux: on the display it's given, xvfb-run's, not a Wayland session's)
unset WAYLAND_DISPLAY
export RECORD_DATA="$sandbox/records"
mkdir -p "$HOME/projects" "$XDG_CONFIG_HOME/baude" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR" "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR" "$RECORD_DATA"
echo "{}" > "$XDG_CONFIG_HOME/baude/settings.json"
test "$HOME" = "$sandbox/home" && test "$BAUDE_SNAPSHOT_RENDER" = 1 || exit 1
python3 - "$case" <<'PY'
from pathlib import Path
import json, os, sqlite3, sys
case = sys.argv[1]
project = Path.home() / "projects/Trail"
(project / ".baude").mkdir(parents=True)
if case.startswith("linked"):
    schema = Path("rust/client-core/src/side_panel/signal/glossary.rs").read_text().split('pub const SCHEMA: &str = "')[1].split('";')[0]
    db = sqlite3.connect(project / ".baude/signal.db")
    db.executescript(schema)
    db.execute("INSERT INTO entity (id,kind,canonical,status) VALUES (1,'file','stations.py','resolved')")
    db.execute("INSERT INTO alias (surface,entity_id) VALUES ('stations.py',1)")
    db.execute("INSERT INTO location (entity_id,role,path,line) VALUES (1,'definition','stations.py',1)")
    db.commit()
    (project / "stations.py").write_text("north = 12\n")
reply = """## What the platform does

The **platform** reads `stations.py` and starts the nightly job. A station that sends nothing is skipped; the station is tried again an hour later.

- The scheduler's queue holds the readings until the
  current job is done.
- `the platform` in code stays as it is, and so does [the platform](https://example.org/platform).

> The user sees the forecast in the Save dialog.

| Step | Who does it |
| --- | --- |
| Clean the readings | the importer |

```
the platform = "code"
```"""
def said(role, text, n):
    content = text if role == "user" else [{"type": "text", "text": text}]
    return json.dumps(dict(type=role, uuid=f"m{n}", cwd=str(project), message=dict(role=role, id=f"m{n}", content=content))) + "\n"
(project / "chat.jsonl").write_text(said("user", "How do the rainfall numbers get into the platform?", 1) + said("assistant", reply, 2))
Path(os.environ["HOME"], "more").write_text(said("user", "I run a small platform on an old laptop.", 3))
page = "# Notes\nThe forecasts come from two stations.\n\n## To learn\n- the platform\n- scheduler queue\n" if case == "notes" else ""
Path(os.environ["RECORD_DATA"], "records.json").write_text(json.dumps(dict(records=[dict(id="log", name="Field notes", pages=dict(Home=page), page="Home", open=["Home"])], notes="markdown", open="log")))
PY
theme=light
case $case in *dark) theme=dark ;; esac
if test "$case" = later; then
    # (said while the chat's open, once it's been looked through)
    (for _ in $(seq 100); do grep -q "Unexplained in 2" "$sandbox/check.log" 2>/dev/null && break; sleep 0.1; done
     cat "$HOME/more" >> "$HOME/projects/Trail/chat.jsonl") &
fi
act=unexplained
if test "$case" = written; then act="unexplained:Forecasts come from two stations."; fi
RECORD_ACT=$act "$1" --chat "$HOME/projects/Trail/chat.jsonl" --snapshot "$sandbox/check.png" --size 1100x860 --scene "$theme" --scene right-shut \
    >"$sandbox/check.log" 2>&1 || { tail "$sandbox/check.log"; exit 1; }
wait
if test -n "${2:-}"; then
    mkdir -p "$2"
    cp "$sandbox/check.png" "$2/$case.png"
fi
# (what's found in the text as written: "The **platform**" there has its ** in it, the pictures show it red as drawn)
job="the nightly job, The scheduler's queue, the readings, the current job"
case $case in
    later) want="Unexplained in 3: $job, the forecast, the readings, the importer" ;;
    notes|written) want="Unexplained in 2: the platform, $job, the platform, the platform, the readings, the importer, the platform" ;;
    *) want="Unexplained in 2: the platform, $job, the platform, the platform, the forecast, the readings, the importer, the platform" ;;
esac
got=$(grep "^Unexplained in" "$sandbox/check.log" | tail -1)
test "$got" = "$want" || { echo "$case: got  $got"; echo "$case: want $want"; exit 1; }
echo "$case: passed"
