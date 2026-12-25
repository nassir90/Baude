# SCENE_SETUP for scenes.sh: a dictation going as the app restarts itself (#773), each case its own run of the app. The
# microphone is never opened: what's heard is speech from a file, and nothing's played. macOS's say writes it; on Linux
# SPEECH is a folder with say.wav and after.wav, the words below said by any speech model.
#
#   BAUDE_VOICE_DIR=COPY SHOT=chat SCENE_SETUP=rust/scenes/dictation-restart.sh rust/scenes/scenes.sh OUT
#
# COPY: a folder with the speech detector, the caption model and Whisper Base (a copy: never the ones you use).
# CASES="menu-on rebuilt-on…": HOW-STATE, all of them if not given; RUNS=N, each N times. DARK=1: drawn dark.
# INPUT=parakeet-v3 (parakeet-v2, parakeet-v3-mlx, whisper, streaming): dictated with that model, in COPY too; menu-sent:
# Enter pressed as it's spoken into, before the restart.
# AFTER_S=S: watched for S seconds after it's back (16; more on a busy computer). Each run of this has a home and a host
# of its own, so several can go at once with different CASES.
# OUT/CASE-N.log has what was in the box and whether it was listening, before and after; OUT/CASE-N.png the window after.
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "dictation-restart.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
[ -n "${DARK:-}" ] && export BAUDE_SCENE_DARK=1
: "${BAUDE_VOICE_DIR:?a copy of the speech models folder}"
export BAUDE_VOICE_DIR
speech() {  # name words
    [ -s "$sandbox/$1.pcm" ] && return
    if [ -n "${SPEECH:-}" ]; then cp "$SPEECH/$1.wav" "$sandbox/$1.wav"; else say -o "$sandbox/$1.wav" --data-format=LEI16@48000 "$2"; fi
    ffmpeg -v error -y -i "$sandbox/$1.wav" -f s16le -ac 1 -ar 48000 "$sandbox/$1.pcm" </dev/null
}
speech say "Please move the tomatoes to the south bed before the end of April and water them every morning until the roots have settled and then add some straw around the stems to keep the soil from drying out in the summer and check the leaves for spots every week."
speech after "The carrots can stay where they are."
# (over a minute of it, a breath between)
for _ in 1 2 3 4 5 6; do cat "$sandbox/say.pcm"; done >"$sandbox/long.pcm"
mkdir -p "$XDG_CONFIG_HOME/baude"
[ -n "${INPUT:-}" ] && mkdir -p "$XDG_DATA_HOME/baude" && printf '{"output": "pocket", "input": "%s"}' "$INPUT" >"$XDG_DATA_HOME/baude/voice-default"
bins=$sandbox/bins
mkdir -p "$bins"
export BAUDE_SCENE_BIN=$bins
status=0
held=; [ "$(uname)" = Darwin ] && held=quit-held-off
for case in ${CASES:-menu-on menu-off program-on rebuilt-on rebuilt-speaking rebuilt-meta menu-stopped menu-hands-free menu-muted menu-pane menu-window menu-frame menu-meta quit-on quit-late-off $held late-on missing-on failed-on failed-frame}; do
    how=${case%%-*} state=${case#*-}
    # (quit-late-off, quit-held-off: nothing dictated, a stand-in for the crash: macOS only for held)
    case $case in quit-late-* | quit-held-*) how=${case%-*} state=${case##*-} ;; esac
    for n in $(seq "${RUNS:-1}"); do
        name=$case-$n
        # (new files: macOS kills one written over after it's been run)
        rm -f "$bins"/*
        cp "$bin" "$bins/baude"
        models= seconds=${AFTER_S:-16}
        case $how in
            program) cp "$bin" "$bins/update"; go="{\"program\":\"$bins/update\"}" ;;
            # (back too late: what was kept, made to say it went down long ago)
            late) printf '#!/bin/sh\nsed -i.old -E '"'"'s/("paused":(true|false),"at":)[0-9.e]+/\\11000/'"'"' "$BAUDE_RESTART_STATE"\nexec "%s" "$@"\n' "$bins/baude" >"$bins/late"; chmod +x "$bins/late"; go="{\"program\":\"$bins/late\"}" ;;
            # (the speech models gone by the time it's back)
            missing) mkdir -p "$sandbox/no-models"; models=$sandbox/no-models go='"menu"' ;;
            # (an update that can't be started)
            failed) go="{\"program\":\"$bins/none\"}" ;;
            *) go="\"$how\"" ;;
        esac
        say=say; [[ $state = speaking || $state = sent ]] && say=long
        export BAUDE_SCENE_AFTER_S=$seconds
        export BAUDE_SCENE_RESTART="{\"how\":$go,\"state\":\"$state\",\"say\":\"$sandbox/$say.pcm\",\"after\":\"$sandbox/after.pcm\",\"shot\":\"$out/$name.png\",\"other\":\"$(id refactor)\"${models:+,\"models\":\"$models\"}}"
        printf '{"restart_on_rebuild": %s}' "$([ "$how" = rebuilt ] && echo true || echo false)" >"$XDG_CONFIG_HOME/baude/settings.json"
        run_app() {
            "$bins/baude" --cwd "$HOME/projects/sessions-proj" --session "$(id login)" --size "${SIZE:-1250x760}" "$@" >>"$out/$name.log" 2>&1 </dev/null &
            local app=$!
            for _ in $(seq 1800); do kill -0 "$app" 2>/dev/null || break; sleep 0.5; done
            kill -KILL "$app" 2>/dev/null && echo "$name: took longer than 15 min"
            wait "$app" 2>/dev/null || { echo "$name failed"; status=1; }
        }
        : >"$out/$name.log"
        run_app
        # (quit, then opened again by its person a moment later)
        [ "$how" = quit ] && BAUDE_SCENE_RESTARTED=1 run_app
        echo "== $name"
        grep "restart-scene" "$out/$name.log" || true
        # (quit with nothing being dictated: nothing was tried)
        [ "$case" = quit-on ] && ! grep -q "before: microphone true" "$out/$name.log" && { echo "$name failed: it never dictated"; status=1; }
        # (what the stand-in's for never came: nothing was tried either)
        tried=
        case $how in quit-late) tried="to take down made while quitting" ;; quit-held) tried="ended by macOS while GPUI is at work" ;; esac
        [ -n "$tried" ] && { ! grep -q "$tried" "$out/$name.log" || grep -q "restart-scene stayed" "$out/$name.log"; } && { echo "$name failed: it wasn't tried"; status=1; }
    done
done
exit $status
