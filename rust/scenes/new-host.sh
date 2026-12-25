#!/usr/bin/env bash
# A host picked beside New session, then a message sent: which host the session started on (BaudeInternal#751). Two
# throwaway daemons linked as a mesh by a stand-in for ssh, "Studio" (the app's own) and "Desk"; the real app driven by
# --scene new-host:CASE:Desk (frontend-gpui/src/shell/new_host_scene.rs, which says what each CASE is). No ssh, no
# agent (the fake claude), nothing of yours read; only the processes it starts are stopped.
#
#   rust/scenes/new-host.sh CASE [N]     KEPT=1: Desk picked before the app starts; OUT=PNG: the window then
#
# Fails unless every try lands on Desk (CASE gone, Desk killed: nowhere, its words back in the box and why said).
# Needs cargo build -p baude-daemon -p baude-testkit and -p frontend-gpui --features snapshot (macOS: and
# runtime-shaders).
set -uo pipefail
source "$(dirname "$0")/two-hosts.sh"
case=${1:?a CASE: draft, typed, at-once, then-new, new-then, gone}

try() (
    two_hosts
    # (a picture: a chat in the left bar, or it's never taken for drawn)
    if [ -n "${OUT:-}" ]; then
        echo '{"folders": {"home": ""}, "chats": [{"key": "tea", "folder": "home", "title": "Tea history", "prompts": ["Search the web for the history of tea"]}], "answers": {}}' >"$box/chats.json"
        seed studio "$box/chats.json"
    fi
    args=(--light --scene "new-host:$case:Desk")
    if [ -n "${KEPT:-}" ]; then
        id=$(sed -nE 's/.*"id":"([^"]+)".*/\1/p' "$box/desk.log" | head -1)
        mkdir -p "$box/studio/config/baude"
        echo "{\"new_session_host\":\"$id\",\"new_session_host_name\":\"Desk\"}" >"$box/studio/config/baude/settings.json"
    else
        args+=(--cwd "$box/studio/home")
    fi
    [ -n "${OUT:-}" ] && args+=(--size 1100x640 --snapshot "$OUT" --scene "wait:${WAIT:-14000}")
    [ "$case" = gone ] && away="new-host picking"
    drive new-host "${args[@]}"
    said=$(grep -E "new-host $case:|panicked" "$box/app.log" || tail -3 "$box/app.log")
    echo "$said"
    if [ "$case" = gone ]; then
        [[ $said == *"landed on [], box \"Which host is this\", said Some("* ]]
    else
        [[ $said == *'landed on ["Desk"], box "", said None'* ]]
    fi
)

n=${2:-1} tries=()
for _ in $(seq "$n"); do try & tries+=("$!"); done
right=0
for t in "${tries[@]}"; do wait "$t" && right=$((right + 1)); done
echo "$case: $right of $n as it should be"
[ "$right" = "$n" ]
