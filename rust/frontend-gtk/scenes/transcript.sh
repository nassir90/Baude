# The transcript's scenes (BaudeInternal#597), sourced by scenes.sh: transcript_env before its host process starts (the
# fake claude's scripted turns, transcript_tour.py's, and the files their replies link to), transcript_scenes after its
# own scenes (its chats seeded from transcript_fixture.json, then each drawn by both apps, light and dark, under
# Default and each theme package given). TRANSCRIPT_ONLY=1: only these.

transcript_env() {
    export FAKE_REPLAY=$sandbox/replay.json
    mkdir -p "$HOME/projects/sessions-proj"
    python3 "$here/transcript_tour.py" "$HOME/projects/sessions-proj" "$FAKE_REPLAY"
    # (the code tab's file: Python's 38b-code-view sample, read out of its scene, and the line of its claim())
    mkdir -p "$HOME/projects/sessions-proj/svc"
    code_line=$(python3 - "$root/tests/scenes_chat.py" "$HOME/projects/sessions-proj/svc/queue.py" <<'PY'
import ast, sys
tree = ast.parse(open(sys.argv[1]).read())
src = next(n.value.value for n in tree.body if isinstance(n, ast.Assign)
           and any(getattr(t, "id", "") == "CODE_SCENE_SOURCE" for t in n.targets))
open(sys.argv[2], "w").write(src)
print(next(i for i, l in enumerate(src.splitlines(), 1) if "def claim" in l))
PY
)
    export code_line
    # (the pictures an ask in a chat shows: the Inbox scenes' fixture logos and app screens)
    python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import inbox_fixture; inbox_fixture.make(sys.argv[2])' \
        "$root/tests" "$HOME/projects/sessions-proj/art"
}

transcript_scenes() {
    local tids
    tids=$(python3 "$here/seed.py" "$root" "$BAUDE_RUNTIME_DIR/host.sock" "$here/transcript_fixture.json")
    tid() { python3 -c 'import json, sys; print(json.loads(sys.argv[1])[sys.argv[2]])' "$tids" "$1"; }
    local themes=(default) mode
    for package in "${packages[@]}"; do themes+=("$package"); done
    for theme_package in "${themes[@]}"; do
        local theme=default
        package=
        if [ "$theme_package" != default ]; then
            package=$theme_package
            theme=$(basename "$package" .baudetheme)
            theme=${theme%%-*}
        fi
        for mode in light dark; do
            shot transcript-top "$theme" "$mode" --session "$(tid tourcards)" --scroll 0
            shot transcript-reply "$theme" "$mode" --session "$(tid tourcards)"
            shot transcript-open "$theme" "$mode" --session "$(tid tourcards)" --scroll 0 --expand
            shot transcript-more "$theme" "$mode" --session "$(tid tourmore)" --scroll 0
            shot transcript-more-end "$theme" "$mode" --session "$(tid tourmore)"
            shot transcript-extra "$theme" "$mode" --session "$(tid tourextra)" --scroll 0 --expand
            shot transcript-extra-end "$theme" "$mode" --session "$(tid tourextra)"
            shot transcript-ask "$theme" "$mode" --session "$(tid askperm)"
            shot transcript-question "$theme" "$mode" --session "$(tid askq)"
            shot transcript-askuser "$theme" "$mode" --session "$(tid askuser)"
            shot transcript-askpics "$theme" "$mode" --session "$(tid askpics)"
            shot transcript-code "$theme" "$mode" --session "$(tid tourcards)" \
                --code "$HOME/projects/sessions-proj/svc/queue.py:$code_line"
        done
    done
}
