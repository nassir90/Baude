#!/bin/bash
# unsent.sh BIN [MODE...]: Record started with changes its host hasn't taken (BIN: record-gpui built with snapshot), each
# case in a sandbox of its own, side by side. marked: a page the host refused. waiting: that, and another notebook still
# to be sent. deleted: a notebook deleted here that its host keeps. OUT=DIR keeps the pictures.
set -u
bin=$1; shift
[ $# -gt 0 ] || set -- marked waiting deleted
case_of() {
  local sandbox mode=${1#look:}; sandbox=$(mktemp -d "${TMPDIR:-/tmp}/unsent.XXXXXX")
  for k in HOME XDG_DATA_HOME XDG_CONFIG_HOME XDG_STATE_HOME XDG_CACHE_HOME XDG_RUNTIME_DIR BAUDE_RUNTIME_DIR RECORD_DATA CLAUDE_CONFIG_DIR; do
    mkdir "$sandbox/$k"; export "$k=$sandbox/$k"
  done
  export BAUDE_SNAPSHOT_RENDER=1 BAUDE_UPDATE=0 BAUDE_SSH=false BAUDE_MENU_BAR=0
  unset WAYLAND_DISPLAY
  touch "$RECORD_DATA/.unsent-fixture"
  echo '{"records": [], "host": "Studio", "books_tab": "notebooks"}' >"$RECORD_DATA/records.json"
  python3 - "$RECORD_DATA/pending-notebooks.json" "$mode" <<'PY'
import json, sys
path, mode = sys.argv[1:]
was = {"Home": "Bring a map.", "Plan": "Meet on Tuesday."}
def book(id, name, plan): return {"id": id, "name": name, "pages": {**was, "Plan": plan}}
books = [book("a", "Field notebook", "Meet on Friday.")]
if mode == "waiting": books.append(book("b", "Recipes", "Leek soup."))
refused = {"a": {"Plan": {"text": "Meet on Friday.", "reason": "Someone else changed Plan. The edits overlap.",
                          "observed": True, "remote": "Meet on Wednesday."}}}
json.dump([{"key": "Studio", "books": books, "was": {b["id"]: [b["name"], was] for b in books},
            "attempted": {}, "refused": refused, "dropping": []}], open(path, "w"))
PY
  RECORD_ACT=unsent:$1 "$bin" --snapshot "${OUT:-$sandbox}/$mode.png" --scene "${SCENE:-light}" --size 1100x720 >"$sandbox/log" 2>&1
  local ended=$?
  if [ $ended = 0 ] && { [ "$mode" != "$1" ] || grep -q "Unsent check passed" "$sandbox/log"; }; then echo "$1: passed"; else
    echo "$1: FAILED (exit $ended)"; ended=1
  fi
  { [ $ended = 0 ] && [ "$mode" = "$1" ]; } || grep -A1 "Unsent\|panicked" "$sandbox/log" | cut -c1-400
  rm -r "$sandbox"
  return $ended
}
running=()
for mode in "$@"; do case_of "$mode" & running+=($!); done
failed=0
for one in "${running[@]}"; do wait "$one" || failed=1; done
exit $failed
