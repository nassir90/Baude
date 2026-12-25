# SCENE_SETUP for scenes.sh: every window put back as it was by a restart (#720), Baude's and Record's, in the running
# apps, by mouse and keys: Settings → Code Font, another font, Restart; ☰ → Restart. Each case restarts twice (record-late:
# three times). The app
# started again is the real one, from a program that first keeps what it's been handed. Nothing's drawn on the screen.
#
#   SHOT=chat SCENE_SETUP=$PWD/rust/scenes/windows-back.sh rust/scenes/scenes.sh OUT
#
# CASES="baude-font record-menu …": all if not given; DARK=1: drawn dark. For each app:
#   font     Code Font's Restart, no newer version there: it restarts at once
#   update   the same with 0.1.2 there: Restart & Update pressed in the dialog it opens
#   without  the same, Restart without updating pressed (Record: with a form of Meta's half filled)
#   menu     ☰ → Restart
# and record-meta: menu, something said to Meta first; record-bot: menu, on a Bot's notebook, which its host has;
# record-late: the same with the host away, restarted twice so, and there again only some seconds into the third start,
# while Meta's box is typed in.
# Something's typed first, in Baude's box and Meta's in Record. OUT/CASE-0.json, -1, -2: what each start was handed (Baude's
# two windows, Record's one); OUT/CASE.png: the window after the second (FINAL: the mouse and keys before it, as
# "key=cmd-, wait=1000", Settings: a font not in use is said there). LOOK=1: only the first start, drawn to
# OUT/CASE-0.png once LOOK_AT (or the case's own) is pressed. Fails if a restart goes to the wrong version, a window comes
# back otherwise than it was, or the font isn't the one picked.
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "windows-back.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
look=light; [ -n "${DARK:-}" ] && look=dark

back_case() (
    app=${1%%-*} case=${1#*-} log=$out/$1.log here=$sandbox/$1
    export BAUDE_APPS_DIR=$here/apps BAUDE_BINS=$here/bin BAUDE_UPDATE=1 BAUDE_APPS_FEED=http://127.0.0.1:9/
    export XDG_CONFIG_HOME=$here/config
    old=$BAUDE_APPS_DIR/gpui/1001 new=$BAUDE_APPS_DIR/gpui/1002
    mkdir -p "$old" "$new" "$here/1" "$here/2" "$here/3" "$XDG_CONFIG_HOME/baude"
    printf '{"auto_update": false, "code_font": "Menlo"}' >"$XDG_CONFIG_HOME/baude/settings.json"
    case $case in
        update | without) printf '{"version_code": 1002, "version_name": "0.1.2", "sha256": "%s"}' "$(printf '3f%.0s' $(seq 32))" >"$BAUDE_APPS_DIR/gpui/installed.json" ;;
    esac
    if [ "$app" = record ]; then
        name=record-gpui from=${BAUDE_RECORD_BIN:-$target/record-gpui}
        # (its own folder, its socket's too: one Record hands what it's asked to the one that runs)
        export RECORD_DATA=$here/record
        mkdir -p "$RECORD_DATA"
        python3 "$here_scenes/windows-back.py" record "$here/0.json" "$RECORD_DATA/records.json" "$(find "$CLAUDE_CONFIG_DIR" -name "$(id login).jsonl" | head -1)" "$([[ $case == bot || $case == late ]] && echo "bot:$(id juniper)" || true)" "$case"
        args=(--scene "$look" --notebook Kitchen --size 1000x640); [ "$look" = dark ] && args=(--dark --notebook Kitchen --size 1000x640)
    else
        name=frontend-gpui from=$bin
        # (a chat of its own: a chat's draft is every window's)
        case $case in font) chat=login ;; update) chat=long ;; without) chat=questions ;; *) chat=refactor ;; esac
        python3 "$here_scenes/windows-back.py" baude "$here/0.json" "$HOME/projects/sessions-proj" "$(id "$chat")" "$(id juniper)"
        args=(--cwd "$HOME/projects/sessions-proj" --session "$(id "$chat")" --size 1250x800 --panel "--$look")
    fi
    # What runs next, in that program's place: keeps what it was handed, then is the real app, its own next put in its
    # place a moment on (a program runs on as it was started).
    next() {  # n program
        cat >"$2.next" <<N
#!/bin/sh
[ "\$1" = --watch-update ] && exit 0
echo "restart $1: \$0" >>"$log"
cp "\$BAUDE_RESTART_STATE" "$out/$name_of-$1.json"
export BAUDE_POINTER='${3:-}' BAUDE_UPDATE=0
$([ "$1" -lt "$times" ] && printf '(sleep 3; mv "%s" "%s") &' "$here/$1/next" "$here/$1/$name")
$([ "$case$1" = late2 ] && printf '(sleep 9; ln "%s" "%s") &' "$served" "$BAUDE_RUNTIME_DIR/host.sock")
exec "$here/$1/$name" "\$@" $([ "$app" = baude ] && printf -- '--%s' "$look") --snapshot "$out/$name_of.png"
N
        chmod 755 "$2.next"
    }
    name_of=$1
    times=2; [ "$case" = late ] && times=3
    if [ "$case" = late ]; then
        served=$BAUDE_RUNTIME_DIR/host.sock
        # (and what the other cases' Records keep there: the usage row, which moves what's under it)
        export BAUDE_RUNTIME_DIR=$here/r XDG_DATA_HOME=$here/data XDG_STATE_HOME=$here/state
        mkdir -p "$XDG_DATA_HOME" "$XDG_STATE_HOME"; mkdir -m 700 "$BAUDE_RUNTIME_DIR"
    fi
    for d in "$old" "$here/1" "$here/2" "$here/3"; do cp -c "$from" "$d/$name" 2>/dev/null || cp "$from" "$d/$name"; done
    pointers=$(python3 "$here_scenes/windows-back.py" pointer "$app" "$case")
    first=$(sed -n 1p <<<"$pointers") second=$(sed -n 2p <<<"$pointers") third=$(sed -n 3p <<<"$pointers")
    for n in $(seq 2 "$times"); do
        next "$n" "$here/$((n - 1))/$name" "$([ "$n" = "$times" ] && echo "${FINAL:-}" || echo "$third")"
        mv "$here/$((n - 1))/$name.next" "$here/$((n - 1))/next"
    done
    next 1 "$old/$name" "$second"
    next 1 "$new/$name" "$second"; mv "$new/$name.next" "$new/$name"
    # (0.1.2 is offered as Baude's program there says it's installed, Record's beside it)
    [ -f "$new/frontend-gpui" ] || { cp "$new/$name" "$new/frontend-gpui"; }
    cp "$here/0.json" "$out/$1-0.json"
    : >"$log"
    if [ -n "${LOOK:-}" ]; then
        BAUDE_RESTART_STATE=$here/0.json BAUDE_POINTER="${LOOK_AT-$first}" ${run[@]+"${run[@]}"} "$old/$name" "${args[@]}" --snapshot "$out/$1-0.png" >>"$log" 2>&1 </dev/null
        exit 0
    fi
    (sleep 3; mv "$old/$name.next" "$old/$name") &
    BAUDE_RESTART_STATE=$here/0.json BAUDE_POINTER="$first" ${run[@]+"${run[@]}"} "$old/$name" "${args[@]}" --snapshot "$out/$1-0.png" >>"$log" 2>&1 </dev/null &
    pid=$!
    for _ in $(seq 240); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
    kill -KILL "$pid" 2>/dev/null && echo "$1: took longer than 120 s"
    wait "$pid" 2>/dev/null || true
    python3 "$here_scenes/windows-back.py" check "$1" "$out" "$here"
)
here_scenes=$here
bad=0 jobs=()
cases="${CASES:-baude-font baude-update baude-without baude-menu record-font record-update record-without record-menu record-meta record-bot record-late}"
for case in $cases; do back_case "$case" & jobs+=($!); done
for job in "${jobs[@]}"; do wait "$job" || bad=1; done
exit $bad
