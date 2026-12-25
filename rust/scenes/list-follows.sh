#!/usr/bin/env bash
# What's done to a chat, or typed, and what the left bar and Open folder then show (BaudeInternal#825): the real app
# driven by --scene list-follows:CASE (frontend-gpui/src/shell/list_follows_scene.rs, which says what each CASE is) on
# the two throwaway hosts of two-hosts.sh.
#
#   rust/scenes/list-follows.sh CASE…     group, away (then the app started again, then Desk), typed, folder; OUT=DIR: DIR/CASE.png, the window after
#
# Fails unless each shows what was done. Needs what new-host.sh needs.
set -uo pipefail
source "$(dirname "$0")/two-hosts.sh"
: "${1:?a CASE: group, away, typed, folder}"

try() (
    case=$1 out=${OUT:-}
    two_hosts
    mkdir -p "$box/desk/home/"{alpha,beta} "$box/studio/config/baude"
    echo '{"group_names":["Review"]}' >"$box/studio/config/baude/settings.json"
    echo '{"folders": {"home": ""}, "chats": [{"key": "tea", "folder": "home", "title": "Tea history", "prompts": ["Search the web for the history of tea"]}, {"key": "bread", "folder": "home", "title": "Bread recipe", "prompts": ["Search the web for a bread recipe"]}], "answers": {}}' >"$box/studio.json"
    echo '{"folders": {"home": ""}, "chats": [{"key": "notes", "folder": "home", "title": "Desk notes", "prompts": ["Search the web for desk notes"]}], "answers": {}}' >"$box/desk.json"
    seed studio "$box/studio.json"
    seed desk "$box/desk.json"
    args=(--light --scene "list-follows:$case" --cwd "$box/studio/home")
    [ -n "$out" ] && OUT=$out/$case.png && args+=(--size 1100x640 --snapshot "$OUT")
    [ "$case" = away ] && away="list-follows away"
    drive list-follows "${args[@]}"
    said=$(grep -E "list-follows $case:|panicked" "$box/app.log" || tail -3 "$box/app.log")
    echo "$said"
    now=${said#*, now }
    if [ "$case" = away ]; then
        # (and the app started again, Desk still stopped, then Desk too)
        kill "$ui" 2>/dev/null; wait "$ui" 2>/dev/null
        OUT='' back='list-follows back' drive list-follows --light --scene list-follows:again --cwd "$box/studio/home" --size 1100x640 --snapshot "$box/again.png"
        again=$(grep -E "list-follows again:|panicked" "$box/app.log" || tail -3 "$box/app.log")
        echo "$again"
        [[ ${again%, now *} == *"Tea history"* && ${again%, now *} != *"Desk notes"* && ${again#*, now } == *"Desk notes"* ]] || return 1
    fi
    case $case in
        group) [[ $said == *"done true"* && $now == '["Tea history"]' ]] ;;
        away) [[ $said == *"done true"*'"Desk notes"'*", now "* && $now != *"Desk notes"* && $now == *"Tea history"* ]] ;;
        typed) [[ $now == *'"New session"'* ]] ;;
        folder) [[ $said == *'opened "beta"' ]] ;;
        *) false ;;
    esac
)

one() { if try "$1"; then echo "$1: as it should be"; else echo "$1: wrong"; false; fi; }
wrong=0 tries=()
for case in "$@"; do one "$case" & tries+=("$!"); done
for t in "${tries[@]}"; do wait "$t" || wrong=1; done
exit $wrong
