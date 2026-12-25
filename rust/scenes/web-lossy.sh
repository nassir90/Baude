# SCENE_SETUP for scenes.sh: Baude for the Web on a chat whose host loses the answer to one message (#754): lossy.sh's
# relay between a real daemon and a real baude-server, and the page driven in a headless Chrome (web-lossy.mjs). Draws
# no window of the app's. CASE: chat, ask (with ASKCHAT=1), reload, cancel,
# tabs (LOSS=lost AWAY=9000: cancelled in one tab with another open), old-tabs and old-gone (#762; with ASKCHAT=1
# LOSS=slow OLD=1 AWAY=7000: another tab opened on an ask while one replies to it on an older host; the first left open,
# or shut meanwhile). WEB_DIST: the page built (web/build.sh); CHROME: a
# headless Chrome; lossy.sh's LOSS, AWAY and TOLD.
#
#   CASE=chat SCENE_SETUP=rust/scenes/web-lossy.sh rust/scenes/scenes.sh OUT
#
# OUT/web.log ends "web CASE passed"; OUT/web-*.png are the page while the host's away and after.
source "$here/lossy.sh"
server=${BAUDE_SERVER_BIN:-$target/baude-server}
port=$((20000 + RANDOM % 20000))
printf 'opensesame\n' | "$server" account add ada --data "$sandbox/web-server"
"$server" serve --listen "127.0.0.1:$port" --data "$sandbox/web-server" --web "${WEB_DIST:-$root/rust/web/dist}" 2>"$out/server.log" &
pids+=($!)
for _ in $(seq 100); do curl -s -o "$sandbox/page" "http://127.0.0.1:$port/" && break; sleep 0.1; done
code=$(curl -s -c "$sandbox/jar" -H "Origin: http://127.0.0.1:$port" -H 'content-type: application/json' \
    -d '{"name":"ada","password":"opensesame"}' "http://127.0.0.1:$port/api/login" >/dev/null
    curl -s -b "$sandbox/jar" -H "Origin: http://127.0.0.1:$port" -X POST "http://127.0.0.1:$port/api/pairings" | sed -E 's/.*"code":"([^"]+)".*/\1/')
"$server" pair "http://127.0.0.1:$port" "$code" --name studio
printf '#!/bin/sh\nexec nc -U "%s"\n' "$BAUDE_RUNTIME_DIR/host.sock" >"$sandbox/connect"
chmod +x "$sandbox/connect"
"$server" dial --command "$sandbox/connect" 2>>"$out/server.log" &
pids+=($!)
node "$here/web-lossy.mjs" "${CHROME:?a headless Chrome}" "$port" "$sandbox/chrome" "$out" "${CASE:-chat}" >"$out/web.log" 2>&1 || true
exit 0
