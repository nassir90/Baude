set -eu
sandbox=$(mktemp -d "${TMPDIR:-/tmp}/read26.XXXXXX")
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
python3 - <<'PY'
from pathlib import Path
import json,sqlite3
schema=Path('rust/client-core/src/side_panel/signal/glossary.rs').read_text().split('pub const SCHEMA: &str = "')[1].split('";')[0]
for folder,word in [('Studio','Lighthouse'),('Garden','Sunflower')]:
 assert Path.home().parent.name.startswith('read26.')
 project=Path.home()/'projects'/folder
 repo=project/'.baude'
 repo.mkdir(parents=True)
 db=sqlite3.connect(repo/'signal.db')
 db.executescript(schema)
 db.execute("INSERT INTO entity (id,kind,canonical,status) VALUES (1,'file',?,'resolved')",(word+'.md',))
 db.execute("INSERT INTO alias (surface,entity_id) VALUES (?,1)",(word,))
 db.execute("INSERT INTO location (entity_id,role,path,line) VALUES (1,'definition',?,1)",(word+'.md',))
 db.commit()
 (project/(word+'.md')).write_text("Notes for Friday")
 (project/'sample.jsonl').write_text(json.dumps(dict(type="user",cwd=str(project),message={"role":"user","content":"Review the "+folder+" notes for Friday."}))+'\n')
PY
touch "$HOME/projects/.reading-fixture"
RECORD_ACT=reading-folders "$1" --snapshot "$sandbox/check.png" --size 1100x720 --scene light >"$sandbox/check.log" 2>&1 || { tail "$sandbox/check.log"; exit 1; }
grep "Reading check passed" "$sandbox/check.log" || { tail "$sandbox/check.log"; exit 1; }
