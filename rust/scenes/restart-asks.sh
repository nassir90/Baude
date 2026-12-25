# SCENE_SETUP for scenes.sh: ☰ → Restart Baude and ☰ → Restart Record with a newer version in place (#720), pressed in the
# running apps, each case its own run, from an apps folder of its own: 0.1.1 runs, 0.1.2 is there. The programs that'd
# run next are stand-ins that only say which they are. Nothing's drawn on the screen.
#
#   SHOT=chat SCENE_SETUP=rust/scenes/restart-asks.sh rust/scenes/scenes.sh OUT
#
# CASES="record-cancel baude-update …": all if not given; APPS="record": that app's only; DARK=1: drawn dark. For each app:
#   look, look-unverified  its dialog, left open               cancel      typed at, Enter, then Esc: nothing restarts,
#   update                 Shift+Tab, Enter: 0.1.2                         nothing typed reaches what's under it, and
#   without                Tab, Enter: 0.1.1 again                         what had the keys has them again
#   round                  Tab three times, Enter: 0.1.1       off         BAUDE_UPDATE=0: 0.1.1 again, nothing asked
#   click                  Restart & Update clicked: 0.1.2
#   unverified             0.1.2's checksum unknown: Restart & Update clicked, then Enter: nothing happens, and the
#                          button beside it, clicked, is Restart without updating
#   unverified-tab         the same, Tab twice, Enter: Restart without updating, Restart & Update passed by
# and record-lands: 0.1.2 is a Record that opens; record-mesh: Mesh, a host's Restart… by keys, Esc twice: the page has the keys again;
# baude-meta: cancel, from Meta's box. OUT/CASE.png: the window at the end, if it's still there.
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "restart-asks.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
sum=$(printf '3f%.0s' $(seq 32))
mkdir -p "$XDG_CONFIG_HOME/baude"
printf '{"auto_update": false}' >"$XDG_CONFIG_HOME/baude/settings.json"

asks_case() (
    app=${1%%-*} case=${1#*-} log=$out/$1.log wants=waited checksum="\"$sum\"" size=1250x760
    case $case in
        look) keys= ;;
        look-unverified) keys= checksum=null ;;
        cancel) keys="type=cake key=enter key=cmd-enter key=cmd-w wait=300 key=escape wait=300 type=+pot wait=1500" ;;
        update) keys="key=shift-tab key=enter" wants=1002 ;;
        without) keys="key=tab key=enter" wants=1001 ;;
        round) keys="key=tab key=tab key=tab key=enter" wants=1001 ;;
        click | lands) keys="left@${GO:-745:451} up" wants=1002 ;;
        unverified) go=${GO_UNVERIFIED:-745:477}; keys="left@$go up key=enter wait=300 left@505:${go#*:} up" checksum=null wants=1001 ;;
        unverified-tab) keys="key=tab key=tab key=enter" checksum=null wants=1001 ;;
        off) keys= wants=1001 ;;
        meta) keys="type=cake key=escape wait=300 type=+pot key=cmd-enter wait=2000" ;;
        mesh) keys="key=shift-tab key=enter wait=500 key=escape wait=500 key=escape wait=300 type=+pot wait=1500" ;;
        *) echo "$1: no such case"; exit 1 ;;
    esac
    here=$sandbox/$1 old=$sandbox/$1/apps/gpui/1001 new=$sandbox/$1/apps/gpui/1002
    export BAUDE_APPS_DIR=$here/apps BAUDE_BINS=$here/bin BAUDE_UPDATE=1 BAUDE_APPS_FEED=http://127.0.0.1:9/ BAUDE_RESTART_STATE=$here/none
    [ "$case" = off ] && export BAUDE_UPDATE=0
    mkdir -p "$old" "$new"
    printf '{"version_code": 1002, "version_name": "0.1.2", "sha256": %s}' "$checksum" >"$BAUDE_APPS_DIR/gpui/installed.json"
    # (the first that runs says so, as Baude goes back to 0.1.1 once this 0.1.2 ends; not 0.1.1 run to watch 0.1.2 start)
    stand_in() { printf '#!/bin/sh\n[ "$1" = --watch-update ] || [ -f "%s" ] || echo %s >"%s"\n' "$here/said" "$2" "$here/said" >"$1.new"; chmod 755 "$1.new"; mv "$1.new" "$1"; }
    stand_in "$new/frontend-gpui" 1002
    stand_in "$new/record-gpui" 1002
    look=light; [ -n "${DARK:-}" ] && look=dark
    if [ "$app" = record ]; then
        name=record-gpui from=${BAUDE_RECORD_BIN:-$target/record-gpui} menu="left@1224:23 up wait=300 left@${RESTART_RECORD:-1000:686} up"
        # (its own socket: one Record hands what it's asked to the one that runs; its own data, with no host to be on: a
        # host's usage is a row more in its menu)
        # (mesh has one: the scene's host, which one Record alone may be on)
        export RECORD_DATA=$here/record
        [ "$case" = mesh ] || export BAUDE_RUNTIME_DIR=$here/r XDG_DATA_HOME=$here/data XDG_STATE_HOME=$here/state
        mkdir -p "$RECORD_DATA" "$XDG_DATA_HOME" "$XDG_STATE_HOME"; mkdir -m 700 -p "$BAUDE_RUNTIME_DIR"
        printf '{"records": [{"id": "scene0000001", "name": "Kitchen", "pages": {"Home": "Green tea"}}], "open": "scene0000001"}' >"$RECORD_DATA/records.json"
        args=(--notebook Kitchen --scene "$look") typed="left@${PAGE:-700:300} up"
        [ "$look" = dark ] && args=(--notebook Kitchen --dark)
        [ "$case" = mesh ] && menu="left@1224:23 up wait=300 left@1000:645 up"
        if [ "$case" = lands ]; then
            cp -c "$from" "$new/real" 2>/dev/null || cp "$from" "$new/real"
            printf '#!/bin/sh\necho 1002 >"%s"\nunset BAUDE_POINTER\nexec "%s" "$@"\n' "$here/said" "$new/real" >"$new/record-gpui"
        fi
    else
        name=frontend-gpui from=$bin menu="left@1229:23 up wait=300 left@${RESTART_BAUDE:-1006:675} up"
        # (cancel's a chat of its own: a chat's draft is every window's)
        chat=login; [ "$case" = cancel ] && chat=refactor
        args=(--cwd "$HOME/projects/sessions-proj" --session "$(id "$chat")" "--$look") typed="type=Green+tea"
        [ "$case" = meta ] && typed="left@107:168 up wait=500 type=Mint+tea"
    fi
    cp -c "$from" "$old/$name" 2>/dev/null || cp "$from" "$old/$name"
    BAUDE_POINTER="$typed $menu wait=500 $keys wait=300" ${run[@]+"${run[@]}"} "$old/$name" "${args[@]}" \
        --snapshot "$out/$1.png" --size "$size" >"$log" 2>&1 </dev/null &
    pid=$!
    # (the program it runs is kept as it was started: what's put in its place is what a restart onto 0.1.1 runs)
    (sleep 4; stand_in "$old/$name" 1001) &
    for _ in $(seq 180); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
    kill -KILL "$pid" 2>/dev/null && echo "$1: took longer than 90 s"
    wait "$pid" 2>/dev/null || true
    got=$(cat "$here/said" 2>/dev/null || { [ -f "$out/$1.png" ] && echo waited; } || true)
    ok=1; [ "$got" = "$wants" ] || ok=
    said=
    page() { python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["records"][0]["pages"]["Home"])' "$RECORD_DATA/records.json"; }
    case $1 in
        record-cancel | record-mesh)
            said=", its page: \"$(page)\""
            [ "$(page)" = "Green tea pot" ] || ok= ;;
        baude-cancel | baude-meta)
            # (what's in the box, as the host keeps it; Meta's sent to say so, as it's kept nowhere)
            tea="Green tea pot" kept=$sandbox/server; [ "$case" = meta ] && tea="Mint tea pot" kept=$FAKE_CLAUDE_LOG
            grep -rqsa "$tea" "$kept" && said=", its box: \"$tea\"" || { ok=; said=", its box isn't \"$tea\""; }
            grep -qs cake "$FAKE_CLAUDE_LOG" && { ok=; said="$said, and a message was sent from under it"; } ;;
    esac
    echo "$1: $([ -n "$ok" ] && echo ok || echo "NOT OK, should be $wants"): ${got:-nothing}$said"
    [ -n "$ok" ]
)

if [ -z "${CASES:-}" ]; then
    for app in ${APPS:-record baude}; do
        for case in look look-unverified cancel update without round click unverified unverified-tab off; do CASES="${CASES:-} $app-$case"; done
        [ "$app" = record ] && CASES="$CASES record-lands record-mesh" || CASES="$CASES baude-meta"
    done
fi
bad=0
# (7 at a time)
set -- $CASES
while [ $# -gt 0 ]; do
    jobs=()
    for _ in 1 2 3 4 5 6 7; do [ $# -gt 0 ] || break; asks_case "$1" & jobs+=($!); shift; done
    for job in "${jobs[@]}"; do wait "$job" || bad=1; done
done
exit $bad
