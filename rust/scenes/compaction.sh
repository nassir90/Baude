# SCENE_SETUP for scenes.sh: a chat open while its agent compacts it by itself (BaudeInternal#819), its summary streamed
# as claude streams it, then the same chat opened again.
#
#   SCENE_SETUP=rust/scenes/compaction.sh rust/scenes/scenes.sh OUT
#
# OUT/compaction-live.png and OUT/compaction-reopened.png are the window; DARK=1: drawn dark. In each the summary's
# folded under the compaction's mark, and only what was typed is the person's.
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "compaction.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
printf '%s' '{"folders": {"f": "projects/notes"}, "chats": [{"key": "notes", "folder": "f", "title": "How settings load", "prompts": ["Part 2: how are they loaded?"]}], "answers": {}}' >"$sandbox/notes.json"
notes=$("$seed" "$BAUDE_RUNTIME_DIR/host.sock" "$sandbox/notes.json" | sed -E 's/.*"notes":"([^"]+)".*/\1/')
draw() {  # NAME MS
    "$bin" --snapshot "$out/compaction-$1.png" --size "${SIZE:-1100x760}" --cwd "$HOME/projects/notes" --session "$notes" \
        --scene "wait:$2" "$([ -n "${DARK:-}" ] && echo --dark || echo --light)" >"$out/compaction-$1.log" 2>&1 </dev/null &
    app=$!
    if [ "$1" = live ]; then
        # (once the chat's open there)
        sleep "${OPEN_S:-10}"
        python3 - "$BAUDE_RUNTIME_DIR/host.sock" "$notes" <<'P'
import json, socket, sys, time
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); f = s.makefile("rw")
def tell(**m): f.write(json.dumps(m) + "\n"); f.flush()
tell(op="hello", client="compaction-scene", req=0)
tell(op="input", session=sys.argv[2], req=1, msg={"type": "user", "message": {"role": "user", "content": "COMPACT, then carry on"}})
while (said := json.loads(f.readline())).get("req") != 1: pass
print("sent:", said.get("op"))
time.sleep(1)
P
    fi
    for _ in $(seq 180); do kill -0 "$app" 2>/dev/null || break; sleep 0.5; done
    kill -KILL "$app" 2>/dev/null && echo "$1: took longer than 90 s"
    wait "$app" 2>/dev/null || { echo "$1 failed"; tail -3 "$out/compaction-$1.log"; }
    echo "drew $1"
}
draw live 25000
draw reopened 500
exit 0
