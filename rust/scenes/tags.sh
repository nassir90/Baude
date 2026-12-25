# SCENE_SETUP for scenes.sh: Signal's names for made-up pull requests, in the seeded chat's folder. For copy-tags (and
# copy-tags:frame, copy-tags:meta) with Signal on, its tags copied the same on screen and out of sight:
#
#   SHOT=chat SCENE_SETUP=rust/scenes/tags.sh SIZE=1250x1500 \
#       EXTRA="--scene signal-on --scene signal-reader:off --scene copy-tags --scene wait:40000" rust/scenes/scenes.sh OUT
#
# (scenes.sh's own home, never yours)
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "tags.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
python3 - "$HOME/projects/sessions-proj" "$root/rust/client-core/src/side_panel/signal/glossary.rs" <<'PY'
import json, sqlite3, sys
from pathlib import Path
folder = Path(sys.argv[1]) / ".baude"
folder.mkdir(parents=True, exist_ok=True)
schema = Path(sys.argv[2]).read_text().split('pub const SCHEMA: &str = "')[1].split('";')[0]
db = sqlite3.connect(folder / "signal.db")
db.executescript(schema)
for i, (name, n, state) in enumerate([("PR #14", 14, "OPEN"), ("acme/garden#9", 9, "MERGED"), ("acme/garden#15", 15, "OPEN")], 1):
    data = dict(number=n, repo="acme/garden", url=f"https://github.com/acme/garden/pull/{n}", state=state)
    db.execute("INSERT INTO entity (id,kind,canonical,status,data) VALUES (?,'pr',?,'resolved',?)", (i, f"acme/garden#{n}", json.dumps(data)))
    db.execute("INSERT INTO alias (surface,entity_id) VALUES (?,?)", (name, i))
db.commit()
PY
