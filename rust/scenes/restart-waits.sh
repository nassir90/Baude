#!/usr/bin/env bash
# What an automatic restart of the app waits for, seen in the running app: a copy of it started on a throwaway daemon
# (scenes.sh's sandbox), one thing open or half done in it, its program file replaced by a script that only says it
# ran. Says, for each, whether the app restarted onto it. Nothing's drawn on the screen; only its own processes stop.
#
#   rust/scenes/restart-waits.sh [CASE ...]     idle typed asking answered menu settings waiting-for; BAUDE_GPUI_BIN: another app
#
# Fails if any does what it shouldn't. Needs what scenes.sh needs.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
app=${BAUDE_GPUI_BIN:-${CARGO_TARGET_DIR:-$here/../target}/debug/frontend-gpui}
cases=("$@"); [ $# = 0 ] && cases=(idle typed asking answered menu settings waiting-for)
box=$(mktemp -d /tmp/baude-restart.XXXXXX)
trap 'rm -rf "$box"' EXIT

one() (
    dir=$box/$1; want=waited; mkdir -p "$dir"
    # (copied, not linked: replaced below)
    cp "$app" "$dir/app"
    case $1 in
        idle) want=restarted; more= ;;
        typed) more="--scene 'type:Why is it slow?' --page btw" ;;
        answered) want=restarted; more="--scene 'ask:Why is it slow?' --page btw" ;;
        asking) more="--scene 'ask:Why is it slow?' --page btw"; export FAKE_SIDE_S=60 ;;
        *) more="--open $1" ;;
    esac
    # (on in a throwaway home's settings; the new program a rename into place, as a build's)
    cat >"$dir/setup.sh" <<S
mkdir -p "\$XDG_CONFIG_HOME/baude"
printf '{"restart_on_rebuild": true}' >"\$XDG_CONFIG_HOME/baude/settings.json"
printf '#!/bin/sh\necho restarted >"$dir/said"\n' >"$dir/new"; chmod 755 "$dir/new"
( sleep 14; mv "$dir/new" "$dir/app" ) & pids+=(\$!)
S
    SCENE_SETUP=$dir/setup.sh BAUDE_GPUI_BIN=$dir/app SHOT=chat \
        EXTRA="--scene restart-watch --scene wait:32000 $more" bash "$here/scenes.sh" "$dir/out" >"$dir/log" 2>&1
    if [ -f "$dir/said" ]; then got=restarted
    elif ls "$dir"/out/*.png >/dev/null 2>&1; then got=waited
    else got="nothing: $(tail -3 "$dir/log")"; fi
    [ -n "${KEEP:-}" ] && cp "$dir"/out/*.png "$KEEP/$1.png" 2>/dev/null
    echo "$1: $got (should have $want)"
    [ "$got" = "$want" ]
)

# (three at a time: each is a daemon and an app)
bad=0 jobs=()
for c in "${cases[@]}"; do
    one "$c" & jobs+=($!)
    if [ ${#jobs[@]} = 3 ]; then for j in "${jobs[@]}"; do wait "$j" || bad=1; done; jobs=(); fi
done
for j in ${jobs[@]+"${jobs[@]}"}; do wait "$j" || bad=1; done
exit $bad
