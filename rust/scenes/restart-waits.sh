#!/usr/bin/env bash
# What an automatic restart of the app waits for, seen in the running app: a copy of it started on a throwaway daemon
# (scenes.sh's sandbox), one thing open or half done in it, its program file replaced by a script that only says it
# ran. Says, for each, whether the app restarted onto it. Nothing's drawn on the screen; only its own processes stop.
#
#   rust/scenes/restart-waits.sh [CASE ...]     idle typed asking answered menu settings waiting-for update-dialog; BAUDE_GPUI_BIN: another app
#
# (idle and answered must restart: with neither run, a watch that's off would pass.) The minute without use isn't
# waited here (BAUDE_UPDATE=0), nor Auto update's own look for a version: it asks the same (app_update.rs, may_restart).
# Fails if any does what it shouldn't. Needs what scenes.sh needs.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
app=${BAUDE_GPUI_BIN:-${CARGO_TARGET_DIR:-$here/../target}/debug/frontend-gpui}
cases=("$@"); [ $# = 0 ] && cases=(idle typed asking answered menu settings waiting-for update-dialog)
box=$(mktemp -d /tmp/baude-restart.XXXXXX)
trap 'rm -rf "$box"' EXIT

stat_s() { stat -f %m "$1" 2>/dev/null || stat -c %Y "$1" 2>/dev/null || echo 9999999999; }

one() (
    dir=$box/$1; want=waited; mkdir -p "$dir"
    # (copied, not linked: replaced below)
    cp "$app" "$dir/app"
    case $1 in
        idle) want=restarted; more= ;;
        typed) want=restarted; more="--scene 'type:Why is it slow?' --page btw" ;;
        answered) want=restarted; more="--scene 'ask:Why is it slow?' --page btw" ;;
        asking) more="--scene 'ask:Why is it slow?' --page btw"; export FAKE_SIDE_S=300 ;;
        *) more="--open $1" ;;
    esac
    # (on in a throwaway home's settings; once the window's settled, the new program renamed into place, as a build's)
    cat >"$dir/setup.sh" <<S
mkdir -p "\$XDG_CONFIG_HOME/baude"
printf '{"restart_on_rebuild": true}' >"\$XDG_CONFIG_HOME/baude/settings.json"
printf '#!/bin/sh\necho restarted >"$dir/said"\n' >"$dir/new"; chmod 755 "$dir/new"
( for _ in \$(seq 1500); do grep -q "^baude: settled" "$dir/out/chat-default-light-gpui.log" 2>/dev/null && break; sleep 0.2; done
  sleep 3; mv "$dir/new" "$dir/app"; touch "$dir/swapped" ) & pids+=(\$!)
S
    SCENE_SETUP=$dir/setup.sh BAUDE_GPUI_BIN=$dir/app SHOT_S=300 SHOT=chat \
        EXTRA="--scene restart-watch --scene wait:40000 $more" bash "$here/scenes.sh" "$dir/out" >"$dir/log" 2>&1
    if [ -f "$dir/said" ]; then got=restarted
    # (still up long enough after it to have gone: looked at every 2 s, 3 looks needed)
    elif png=$(ls "$dir"/out/*.png 2>/dev/null) && [ $(($(stat_s "$png") - $(stat_s "$dir/swapped"))) -ge 12 ]; then got=waited
    else got="nothing: $(tail -3 "$dir/log")"; fi
    [ -n "${KEEP:-}" ] && cp "$dir"/out/*.png "$KEEP/$1.png" 2>/dev/null
    echo "$1: $got (should have $want)"
    [ "$got" = "$want" ]
)

# (all at once: each mostly waits)
bad=0 jobs=()
for c in "${cases[@]}"; do one "$c" & jobs+=($!); done
for j in "${jobs[@]}"; do wait "$j" || bad=1; done
exit $bad
