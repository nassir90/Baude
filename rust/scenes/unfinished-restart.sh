# SCENE_SETUP for scenes.sh: what's written and picked and not sent as the app restarts (BaudeInternal#778): an agent's
# questions half answered, an Inbox ask's form and reply with files on it, Meta's box and a form of Meta's, a
# side question answered and what's typed under it and over it.
#
#   ASKING=form SHOT=chat SCENE_SETUP=rust/scenes/unfinished-restart.sh rust/scenes/scenes.sh OUT
#
# CASES="menu itself": ☰ → Restart Baude, and by itself onto a new program file (it goes a minute after). DARK=1: drawn
# dark. OUT/CASE.log says of each whether it's back; OUT/CASE-before-*.png and OUT/CASE-after-*.png are the window.
# Fails if any isn't.
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "unfinished-restart.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
[ -n "${DARK:-}" ] && export BAUDE_SCENE_DARK=1
asked=$("$seed" --question "$BAUDE_RUNTIME_DIR/host.sock" "$HOME/projects/sessions-proj")
status=0
for case in ${CASES:-menu itself}; do
    # (a folder of its own: macOS kills a program written over after it's been run)
    export BAUDE_SCENE_BIN=$sandbox/bins-$case
    mkdir -p "$BAUDE_SCENE_BIN" "$XDG_CONFIG_HOME/baude"
    cp "$bin" "$BAUDE_SCENE_BIN/baude"
    itself=$([ "$case" = itself ] && echo true || echo false)
    export BAUDE_SCENE_UNFINISHED="{\"by_itself\":$itself,\"shots\":\"$out/$case\"}"
    printf '{"restart_on_rebuild": %s}' "$itself" >"$XDG_CONFIG_HOME/baude/settings.json"
    "$BAUDE_SCENE_BIN/baude" --cwd "$HOME/projects/sessions-proj" --session "$asked" --size "${SIZE:-1250x860}" >"$out/$case.log" 2>&1 </dev/null &
    app=$!
    for _ in $(seq 1800); do kill -0 "$app" 2>/dev/null || break; sleep 0.5; done
    kill -KILL "$app" 2>/dev/null && echo "$case: took longer than 15 min"
    wait "$app" 2>/dev/null || status=1
    echo "== $case"
    grep "unfinished-scene\|panicked" "$out/$case.log" || true
    [ "$(grep -c "unfinished-scene.*: back$" "$out/$case.log")" = 9 ] || status=1
done
exit $status
