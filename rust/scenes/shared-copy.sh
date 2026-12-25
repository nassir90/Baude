#!/usr/bin/env bash
# The Shared docs kept on one throwaway host ("Desk"), read from another ("Studio") with Desk gone (BaudeInternal#829):
# the app's Shared page, drawn.
#
#   rust/scenes/shared-copy.sh OUT.png     (DARK=1: dark; HERE=1: Desk still there)
#
# Needs what new-host.sh does. BAUDE_GPUI_BIN, BAUDE_DAEMON_BIN: another build's, for a before.
set -uo pipefail
source "$(dirname "$0")/two-hosts.sh"
out=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
# ask HOST JSON: one request of a host's, its answer
ask() {
    python3 - "$box/$1/run/host.sock" "$2" <<'P'
import socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(20); s.connect(sys.argv[1]); s.sendall(sys.argv[2].encode() + b"\n")
for line in s.makefile():
    if '"ping"' not in line: print(line, end=""); break
P
}
(
    two_hosts
    write() { ask desk '{"op":"bot_docs","session":"shared","action":"write","req":1,"path":"'"$1"'","text":"'"$2"'"}' >/dev/null; }
    write Home.md '# Garden\n\nWhat every agent should know of the garden. The beds are in [[Garden:Beds]], who waters when in [[Watering]].\n\n- Nothing is sown before the last frost\n- Seeds are ordered in January\n'
    write Garden/Beds.md '# Beds\n\n1. Beans, by the wall\n2. Courgettes\n3. Left empty this year\n'
    write Watering.md '# Watering\n\nEvery evening from May, before eight.\n'
    # (the app opens what it's asked to once there's a chat to list)
    echo '{"folders": {"home": ""}, "chats": [{"key": "tea", "folder": "home", "title": "Tea history", "prompts": ["Search the web for the history of tea"]}], "answers": {}}' >"$box/studio.json"
    seed studio "$box/studio.json"
    # (Studio has read them once it says so to its chats: it writes what it read beside its state; an older build doesn't)
    for _ in $(seq 60); do [ -e "$box/studio/server/shared-copy.json" ] && break; sleep 1; done
    if [ -z "${HERE:-}" ]; then
        { kill -9 "$desk"; wait "$desk"; } 2>/dev/null || true
        rm -f "$box/desk/run/host.sock"; desk=
        sleep 3
    fi
    args=(--size "${SIZE:-1000x620}" --cwd "$box/studio/home" --open shared --scene wait:4000 --snapshot "$out")
    [ -n "${DARK:-}" ] && args+=(--dark) || args+=(--light)
    OUT=1 drive shared "${args[@]}"
    grep -E "panicked|error" "$box/app.log" || true
)
