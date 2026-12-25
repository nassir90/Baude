# SCENE_SETUP for scenes.sh: Baude restarted onto a new version that crashes as it starts, or comes up (#720), each case
# its own run of the app, from an apps folder and commands of its own. Nothing's drawn on the screen.
#
#   SHOT=chat SCENE_SETUP=rust/scenes/update-start.sh rust/scenes/scenes.sh OUT
#
# CASES="crash works …": all but the slow ones if not given. DARK=1: drawn dark. CHAT=1: in a chat, not a new one. Version 0.1.1 runs, 0.1.2 is in place:
#   crash         it ends before it has a window        crash-late    it ends 3 s after its window's opened
#   works         it comes up and is kept               quit          it's quit 2 s after its window's opened
#   opened        0.1.1 closed and opened by hand       opened-crash  the same, and 0.1.2 ends at once
#   two           two of the app open, both restarted onto it, both ended 3 s after
#   without       ☰ → Restart Baude → Restart without updating
# and two of about 90 s, Auto update on and nobody at it:
#   idle          it restarts onto 0.1.2 by itself      without-idle  not after Restart without updating
# and, to compare how long the restart takes with works' (macOS checks a program file before its first start):
#   unchecked     works, onto a file the system hasn't checked
# OUT/CASE.log has each process as its window opened, and what the last had; OUT/CASE.png its window. Fails if a case
# ends on the wrong version, its draft gone, or the baude command running one that didn't come up.
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "update-start.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
mkdir -p "$XDG_CONFIG_HOME/baude" "$sandbox/feed"
printf '{"auto_update": true}' >"$XDG_CONFIG_HOME/baude/settings.json"
case $(uname -sm) in
    "Darwin arm64") machine=aarch64-apple-darwin ;;
    Darwin*) machine=x86_64-apple-darwin ;;
    *aarch64) machine=aarch64-unknown-linux-gnu ;;
    *) machine=x86_64-unknown-linux-gnu ;;
esac
sum=$(printf '3f%.0s' $(seq 32))
printf '{"apps": [{"app": "gpui", "target": "%s", "versionCode": 1002, "versionName": "0.1.2", "file": "none.tar.zst", "size": 1, "sha256": "%s"}]}' "$machine" "$sum" >"$sandbox/feed/feed.json"
port=$((20000 + RANDOM % 20000))
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$sandbox/feed" >/dev/null 2>&1 &
pids+=($!)
for _ in $(seq 50); do curl -s "http://127.0.0.1:$port/feed.json" >/dev/null && break; sleep 0.1; done

update_case() (
    case=$1 apps=1 log=$out/$1.log does=update ends=1002 draft=1 follow=0 unchecked=false
    export BAUDE_APPS_DIR=$sandbox/$case/apps BAUDE_BINS=$sandbox/$case/bin
    old=$BAUDE_APPS_DIR/gpui/1001 new=$BAUDE_APPS_DIR/gpui/1002
    mkdir -p "$old" "$new"
    # (cp -c: a copy that takes no room, on a Mac)
    for d in "$old" "$new"; do cp -c "$bin" "$d/frontend-gpui" 2>/dev/null || cp "$bin" "$d/frontend-gpui"; done
    printf '{"version_code": 1002, "version_name": "0.1.2", "sha256": "%s"}' "$sum" >"$BAUDE_APPS_DIR/gpui/installed.json"
    crash() { rm "$new/frontend-gpui"; printf '#!/bin/sh\necho "update-scene crashes: 1002" >&2\nexit 1\n' >"$new/frontend-gpui"; chmod +x "$new/frontend-gpui"; }
    case $case in
        crash) crash; ends=1001 ;;
        crash-late) echo 3000 >"$new/crash-after"; ends=1001 ;;
        two) echo 3000 >"$new/crash-after"; ends=1001 apps=2 ;;
        works) ;;
        unchecked) unchecked=true ;;
        quit) echo 2000 >"$new/quit-after" ;;
        opened) does=nothing draft= ;;
        opened-crash) crash; does=nothing draft= ends=1001 ;;
        without) does=without ends=1001 ;;
        without-idle) does=without ends=1001 follow=85 ;;
        idle) does=nothing draft= follow=85 ;;
        *) echo "$case: no such case"; exit 1 ;;
    esac
    # (0.1.2 came while it was open, as after a restart: opened by hand it'd go onto it at once)
    case $case in opened*) ;; *) export BAUDE_RESTART_STATE=$sandbox/none ;; esac
    dark=false; [ -n "${DARK:-}" ] && dark=true
    export BAUDE_SCENE_UPDATE="{\"do\":\"$does\",\"follow_s\":$follow,\"unchecked\":$unchecked,\"new_chat\":$([ -n "${CHAT:-}" ] && echo false || echo true),\"shot\":\"$out/$case.png\",\"dark\":$dark}"
    chat=(); [ -n "${CHAT:-}" ] && chat=(--session "$(id login)")
    open_app() {
        BAUDE_UPDATE=1 BAUDE_APPS_FEED=http://127.0.0.1:$port/feed.json \
            ${run[@]+"${run[@]}"} "$old/frontend-gpui" --cwd "$HOME/projects/sessions-proj" ${chat[@]+"${chat[@]}"} --size "${SIZE:-1250x760}" >>"$log" 2>&1 </dev/null
    }
    : >"$log"
    [ "$apps" = 2 ] && (sleep 1; open_app) &
    open_app &
    app=$!
    # (a crash is another process taking over: over once none of this case's is left)
    left() { kill -0 "$app" 2>/dev/null || pgrep -f "$BAUDE_APPS_DIR/gpui/" >/dev/null; }
    for _ in $(seq 600); do left || break; sleep 0.25; done
    left && { echo "$case: took longer than 150 s"; pkill -KILL -f "$BAUDE_APPS_DIR/gpui/"; }
    runs=$(grep -o 'gpui/[0-9]*/' "$BAUDE_BINS/baude" 2>/dev/null | tr -dc 0-9)
    said=$(grep "update-scene" "$log" | sed 's/update-scene //' | paste -sd ';' - | sed 's/;/; /g')
    ok=1
    if [ "$case" = quit ]; then
        { grep -q "quits: 1002" "$log" && [ "$(grep -c "opened: 1001" "$log")" = 1 ]; } || ok=
    else
        [ "$(grep -c "update-scene ends: $ends" "$log")" = "$apps" ] || ok=
        [ "$ends" = 1002 ] || [ "$does" = without ] || grep -q "bar \"Baude 0.1.2 didn't start here: still on" "$log" || ok=
        [ -z "$draft" ] || grep -q 'box "Notes for the garden: water the tomatoes"' "$log" || ok=
    fi
    [ "$runs" = "$ends" ] || ok=
    as="NOT OK, should end on $ends"; [ -n "$ok" ] && as=ok
    echo "$case: $as: ${said:-nothing}; the baude command runs ${runs:-none}"
    [ -n "$ok" ]
)

bad=0 jobs=()
for case in ${CASES:-crash crash-late two works quit opened opened-crash without}; do update_case "$case" & jobs+=($!); done
for job in "${jobs[@]}"; do wait "$job" || bad=1; done
exit $bad
