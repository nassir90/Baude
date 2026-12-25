# SCENE_SETUP for scenes.sh: the chat's box in every state of voice, with nothing in it and with a draft, light and dark:
# the states the phone's rig draws (Screens.voiceStates), for the two side by side (BaudeInternal#806). No microphone is
# opened and nothing's played.
#
#   SHOT=chat SCENE_SETUP=rust/scenes/voice-states.sh rust/scenes/scenes.sh OUT
#
# STATES="listening words…": only those. Writes OUT/<light|dark>/[draft-]STATE.png.
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "voice-states.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
status=0
for mode in light dark; do
    mkdir -p "$out/$mode"
    for draft in "" draft-; do
        for state in ${STATES:-idle hold starting listening words sending error call-starting call-listening call-words}; do
            "$bin" --cwd "$HOME/projects/sessions-proj" --session "$(id login)" --size "${SIZE:-760x620}" "--$mode" \
                --scene "voice:state-$draft$state" --snapshot "$out/$mode/$draft$state.png" >"$out/$mode/$draft$state.log" 2>&1 </dev/null &
            app=$!
            for _ in $(seq $((${SHOT_S:-180} * 2))); do kill -0 "$app" 2>/dev/null || break; sleep 0.5; done
            kill -KILL "$app" 2>/dev/null && echo "$mode $draft$state: took longer than ${SHOT_S:-180} s"
            wait "$app" 2>/dev/null || { echo "$mode $draft$state failed"; status=1; }
        done
    done
done
exit $status
