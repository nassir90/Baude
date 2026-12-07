# The chat chrome's scenes (BaudeInternal#597: banners, bars, menus, dialogs, tiles), sourced by scenes.sh with its
# sandbox, host and shot helpers in place. Each app's put in the scene's state (tests/rust_shots_chrome.py: the Python
# app's side; BAUDE_SCENE: the Rust app's), says it's ready in a file, and the screen's grabbed then (menus and popovers
# are surfaces of their own, not in a window's own snapshot). Only the processes started here are stopped.

chrome_grab() {  # ready-file out.png pid
    local ready=$1 png=$2 pid=$3
    for _ in $(seq 450); do
        [ -f "$ready" ] && break
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.2
    done
    if [ -f "$ready" ]; then
        python3 -c 'import sys; from PIL import ImageGrab; w, h = map(int, sys.argv[3].split("x"))
ImageGrab.grab(xdisplay=sys.argv[1]).crop((0, 0, w, h)).save(sys.argv[2])' "$DISPLAY" "$png" "$size"
    fi
    kill -TERM -- "-$pid" 2>/dev/null || true
    sleep 0.5
    kill -KILL -- "-$pid" 2>/dev/null || true
    rm -f "$ready"
}

chrome_shot() {  # scene theme mode
    local scene=$1 theme=$2 mode=$3 base chat
    base="$out/$scene-$theme-$mode"
    chat=$(python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import rust_shots_chrome as c, rust_shots_composer as m
print({**c.SCENES, **m.SCENES}[sys.argv[2]])' "$root/tests" "$scene")
    local both=(--size "$size" --cwd "$proj") python_chat=() rust_chat=()
    case $chat in
        chat) both+=(--session "$(id login)") ;;
        long) both+=(--session "$(id long)") ;;
        missing) both+=(--session 00000000-0000-4000-8000-00000000dead) ;;
        busy)  # (a chat of each app's own, asking (its turn running) as the scene starts: one app's queue isn't the other's)
            local fresh
            fresh=$(python3 "$here/seed.py" "$root" "$BAUDE_RUNTIME_DIR/host.sock" <(python3 -c 'import json, sys
d = json.load(open(sys.argv[1])); login = next(c for c in d["chats"] if c["key"] == "login")
busy = {**login, "allow": False, "ask": True}
print(json.dumps({**d, "chats": [{**busy, "key": "python"}, {**busy, "key": "rust"}]}))' "$here/fixture.json"))
            python_chat=(--session "$(python3 -c 'import json, sys; print(json.loads(sys.argv[1])["python"])' "$fresh")")
            rust_chat=(--session "$(python3 -c 'import json, sys; print(json.loads(sys.argv[1])["rust"])' "$fresh")") ;;
    esac
    [ "$mode" = dark ] && both+=(--dark)
    [ "$theme" != default ] && both+=(--theme "$package")
    setsid dbus-run-session -- python3 "$here/python_shot.py" "$root" "$base-python.unused.png" "${both[@]}" \
        --scene "$scene" --ready "$base.python.ready" "${python_chat[@]}" >"$base-python.log" 2>&1 </dev/null &
    chrome_grab "$base.python.ready" "$base-python.png" $!
    BAUDE_SCENE=$scene BAUDE_READY_FILE=$base.rust.ready setsid dbus-run-session -- "$bin" "${both[@]}" "${rust_chat[@]}" \
        >"$base-rust.log" 2>&1 </dev/null &
    chrome_grab "$base.rust.ready" "$base-rust.png" $!
    [ -f "$base-python.png" ] && [ -f "$base-rust.png" ] && python3 "$here/pair.py" "$base-python.png" "$base-rust.png" "$base.png" "$scene · $theme · $mode"
    echo "drew $scene $theme $mode"
}

# (and the composer's: tests/rust_shots_composer.py, its files made in the project folder first)
chrome_scenes=${CHROME_SCENES:-find menu rename trash groups zoom tiles missing typed slash mention attached model effort mode queued}
python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import rust_shots_composer as m; m.files(sys.argv[2])' "$root/tests" "$proj"
package=
for mode in light dark; do
    for scene in $chrome_scenes; do chrome_shot "$scene" default "$mode"; done
done
for package in "${packages[@]}"; do
    name=$(basename "$package" .baudetheme)
    name=${name%%-*}
    for mode in light dark; do
        for scene in $chrome_scenes; do chrome_shot "$scene" "$name" "$mode"; done
    done
done
