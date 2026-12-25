# SCENE_SETUP for scenes.sh: the host's answer to one message lost, and the host away for a while after (#743; testkit's
# lossy-host, put between the app and the scene's own daemon). LOSE: words the message holds; AWAY: how long, in ms;
# LOSS=lost: the message never gets there either; LOSS=slow: nothing's lost, its answer is AWAY late. OLD=1: the host says
# it's too old to take a message once by its id. TOLD: what told.txt lists (a pattern; LOSE).
#
#   SHOT=chat SCENE_SETUP=rust/scenes/lossy.sh EXTRA="--scene voice:lost-answer:chat --scene wait:15000" \
#       rust/scenes/scenes.sh OUT
#
# AGAIN: the app started once more after the first has quit, with these flags, as "--scene voice:lost-answer:again
# --scene wait:16000": its log and picture are again-default-light-gpui's.
#
# The log ends "lost-answer CASE passed"; OUT/told.txt is what the agent was given.
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "lossy.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
# (the app's own folder for sockets: the relay's; the daemon keeps its own)
daemon_sock=$BAUDE_RUNTIME_DIR/host.sock
export BAUDE_RUNTIME_DIR=$sandbox/lossy
mkdir -m 700 "$BAUDE_RUNTIME_DIR"
"$target/lossy-host" "$BAUDE_RUNTIME_DIR/host.sock" "$daemon_sock" \
    "${LOSE:-Buy oat milk}" "${AWAY:-4000}" "${LOSS:-taken}" ${OLD:+old} 2>"$out/lossy.log" &
pids+=($!)
for _ in $(seq 100); do [ -S "$BAUDE_RUNTIME_DIR/host.sock" ] && break; sleep 0.1; done
trap '[ -z "${AGAIN:-}" ] || EXTRA=$AGAIN shot again default light --session "$(id login)" --panel; grep -E "${TOLD:-${LOSE:-Buy oat milk}}" "$FAKE_CLAUDE_LOG" >"$out/told.txt" || true; cleanup' EXIT
