# The transcript's scenes (BaudeInternal#597), sourced by scenes.sh: transcript_env before its host process starts (the
# fake claude's scripted turns, transcript_tour.py's, and the files their replies link to), transcript_scenes after its
# own scenes (its chats seeded from transcript_fixture.json, then each drawn by both apps, light and dark, under
# Default and each theme package given). TRANSCRIPT_ONLY=1: only these.

transcript_env() {
    export FAKE_REPLAY=$sandbox/replay.json
    mkdir -p "$HOME/projects/sessions-proj"
    python3 "$here/transcript_tour.py" "$HOME/projects/sessions-proj" "$FAKE_REPLAY"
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
            shot transcript-open "$theme" "$mode" --session "$(tid tourcards)" --scroll 0 --open
            shot transcript-more "$theme" "$mode" --session "$(tid tourmore)" --scroll 0
            shot transcript-more-end "$theme" "$mode" --session "$(tid tourmore)"
            shot transcript-ask "$theme" "$mode" --session "$(tid askperm)"
            shot transcript-question "$theme" "$mode" --session "$(tid askq)"
            shot transcript-askuser "$theme" "$mode" --session "$(tid askuser)"
        done
    done
}
