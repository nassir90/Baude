#!/usr/bin/env bash
# Baude's scenes, drawn offscreen by the GPUI desktop: a throwaway HOME and XDG folders, no ssh (BAUDE_SSH=false), the
# fake claude (rust/testkit's fake-claude), the Rust daemon on a socket of its own, seeded with fixture.json's chats
# (seed-scenes); each scene drawn by the app (--snapshot: GPUI's own frame, BAUDE_SNAPSHOT_RENDER), in light and
# dark, under Default and each theme package given. Writes OUT/<scene>-<theme>-<mode>-gpui.png. Only the processes it
# starts are stopped.
#
#   rust/scenes/scenes.sh OUT [PACKAGE.baudetheme ...]
#
# Needs the Rust suite built (cargo build -p frontend-gpui --features snapshot -p baude-daemon -p baude-testkit; on
# macOS --features snapshot,runtime-shaders); on Linux, Xvfb and dbus-run-session.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
shift
packages=("$@")
target=${CARGO_TARGET_DIR:-$root/rust/target}/debug
bin=${BAUDE_GPUI_BIN:-$target/frontend-gpui}
daemon=${BAUDE_DAEMON_BIN:-$target/baude-daemon}
seed=$target/seed-scenes

sandbox=$(mktemp -d /tmp/baude-scenes.XXXXXX)
pids=()
cleanup() {
    for pid in ${pids[@]+"${pids[@]}"}; do kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true; done
    # (a host stops its agents as it goes: given up to 15 s on a busy computer, as killed first it'd leave them running)
    for _ in $(seq 75); do
        local left=
        for pid in ${pids[@]+"${pids[@]}"}; do kill -0 "$pid" 2>/dev/null && left=1; done
        [ -z "$left" ] && break
        sleep 0.2
    done
    for pid in ${pids[@]+"${pids[@]}"}; do kill -KILL -- "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null || true; done
    rm -rf "$sandbox"
}
trap cleanup EXIT

export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_CLAUDE=$target/fake-claude FAKE_CLAUDE_LOG=$sandbox/fake.log
export FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1
export BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0
# (GPUI's own frame read back, not the screen's copy of the window: offscreen, nothing brought to the front)
export BAUDE_SNAPSHOT_RENDER=1
if [ -n "${VIDEO:-}" ]; then
    video_dir=$(cd "$(dirname "$VIDEO")" && pwd)
    export SCENE_VIDEO=$video_dir/$(basename "$VIDEO")
    [ -f "$SCENE_VIDEO" ] || { echo "VIDEO: no file at $VIDEO" >&2; exit 1; }
fi
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR"
mkdir -m 700 -p "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
# (a terminal's prompt: never this machine's name)
printf '%s\n' "PROMPT='%1~ %% '" >"$HOME/.zshrc"
printf '%s\n' "PS1='\\W \$ '" >"$HOME/.bashrc"
FAKE_ANSWERS=$("$seed" --answers "$here/fixture.json")
export FAKE_ANSWERS

# (Linux: a display of its own, never the desktop's; macOS draws offscreen by itself)
run=()
if [ "$(uname)" = Linux ]; then
    display=:$((90 + RANDOM % 400))
    setsid Xvfb "$display" -screen 0 1600x1000x24 -nolisten tcp >/dev/null 2>&1 &
    pids+=($!)
    export DISPLAY=$display
    unset WAYLAND_DISPLAY
    # (GTK's file service would mount itself in the sandbox, which then can't be removed)
    export GVFS_DISABLE_FUSE=1
    run=(dbus-run-session --)
fi
# (SENDNOW=1: each fake command a long one, so one's still running as Send now's pressed)
# (SCENES=subagent-panes: its subagents at work till the shots are taken, the first with 2 MB done before)
[ "${SCENES:-}" = subagent-panes ] && export FAKE_AGENTS_S=600 FAKE_AGENT_DID=${FAKE_AGENT_DID:-460}
[ -n "${SENDNOW:-}" ] && export FAKE_STEPS=2 FAKE_STEP_S="${FAKE_STEP_S:-40}"
# (SCENES=missing: the host as if it had no Docker, kubectl or git)
[ "${SCENES:-}" = missing ] && export BAUDE_HIDE_DEPS=docker,kubectl,git
"$daemon" serve --no-menu-bar --name studio --state "$sandbox/server" --socket "$BAUDE_RUNTIME_DIR/host.sock" \
    --exit-after-hours 0 >"$sandbox/host.log" 2>&1 </dev/null &
pids+=($!)
for _ in $(seq 100); do [ -S "$BAUDE_RUNTIME_DIR/host.sock" ] && break; sleep 0.2; done
ids=$("$seed" "$BAUDE_RUNTIME_DIR/host.sock" "$here/fixture.json")
id() { sed -E 's/.*"'"$1"'":"([^"]+)".*/\1/' <<<"$ids"; }
# (WEB=1: a chat more, "Tea history", whose turn searched the web: its WebSearch card; $web its id)
if [ -n "${WEB:-}" ]; then
    printf '%s' '{"folders": {"home": ""}, "chats": [{"key": "tea", "folder": "home", "title": "Tea history", "prompts": ["Search the web for the history of tea"]}], "answers": {}}' >"$sandbox/web.json"
    web=$("$seed" "$BAUDE_RUNTIME_DIR/host.sock" "$sandbox/web.json" | sed -E 's/.*"tea":"([^"]+)".*/\1/')
fi
# (SENDNOW=1: a chat at work on a command, a message queued for it: $steps its id)
[ -n "${SENDNOW:-}" ] && steps=$("$seed" --steps "$BAUDE_RUNTIME_DIR/host.sock" "$HOME/projects/sessions-proj")
# (ASKCHAT=1: a chat whose agent asked its person in the Inbox, a long ask: $askchat its id)
[ -n "${ASKCHAT:-}" ] && askchat=$("$seed" --ask-chat "$BAUDE_RUNTIME_DIR/host.sock" "$HOME/projects/sessions-proj")
# (ASKING=1: the Bot Juniper's task "Nightly build" run, waiting on a press in the Inbox: a run waiting for input)
if [ -n "${ASKING:-}" ]; then "$seed" --asking "$BAUDE_RUNTIME_DIR/host.sock" "$(id juniper)" || echo "no fixture task"; fi
# (PICTURES=1: Juniper's task "Launch posters" run, two asks with pictures waiting in the Inbox: its Pictures; with
# VIDEO=<an .mp4> a third, which plays it: SCENE_VIDEO, set before the host starts, its tasks' env)
if [ -n "${PICTURES:-}" ]; then "$seed" --pictures "$BAUDE_RUNTIME_DIR/host.sock" "$(id juniper)" || echo "no fixture pictures"; fi
# (SCENE_SETUP: a script sourced here, the host up and seeded, to add what a scene needs: more hosts, their
# servers.json; a process it starts goes in pids to be stopped)
[ -n "${SCENE_SETUP:-}" ] && source "$SCENE_SETUP"
proj=$HOME/projects/sessions-proj
size=${SIZE:-1250x760}

# limit PID NAME: an app drawing NAME waited for, and stopped if it takes too long
limit() {
    # (90 s at most, or SHOT_S: no timeout(1) on macOS)
    for _ in $(seq $((${SHOT_S:-90} * 2))); do kill -0 "$1" 2>/dev/null || break; sleep 0.5; done
    if kill -0 "$1" 2>/dev/null; then
        # (Linux: the app's under dbus-run-session, so its children too)
        pkill -KILL -P "$1" 2>/dev/null || true
        kill -KILL "$1" 2>/dev/null || true
        echo "$2: took longer than ${SHOT_S:-90} s"
    fi
}
shot() {  # scene theme mode [args for the app]
    local scene=$1 theme=$2 mode=$3 base
    shift 3
    base="$out/$scene-$theme-$mode"
    local args=(--snapshot "$base-gpui.png" --size "$size" --cwd "$proj" "$@")
    # (EXTRA: more of the app's own flags, as "--scene held:Done")
    [ -n "${EXTRA:-}" ] && eval "args+=($EXTRA)"
    [ "$mode" = dark ] && args+=(--dark) || args+=(--light)
    [ "$theme" != default ] && args+=(--theme "$package")
    ${run[@]+"${run[@]}"} "$bin" "${args[@]}" >"$base-gpui.log" 2>&1 </dev/null &
    local app=$!
    limit "$app" "$scene $theme $mode"
    wait "$app" 2>/dev/null || { echo "$scene $theme $mode failed:"; grep -m3 -A3 panicked "$base-gpui.log" || true; }
    echo "drew $scene $theme $mode"
}

package=
drawing=()
if [ -n "${SHOT:-}" ]; then
    # (one scene, light, for a fix round's before and after: chat, empty, long, or what --open takes; "{login}" the
    # seeded chat's id)
    case "$SHOT" in
        chat) shot chat default light --session "$(id login)" --panel ;;
        chat-dark) shot chat default dark --session "$(id login)" --panel ;;
        empty) shot empty default light ;;
        markdown-file) shot markdown-file default light --session "$(id login)" --open markdown-file ;;
        reply-bar) shot reply-bar default light --session "$(id login)" --open ask-long:reply ;;
        ask-long) shot ask-long default light --session "$(id login)" --open ask-long ;;
        page-editor) shot page-editor default light --session "$(id login)" --open page-editor ;;
        inbox-reply) shot inbox-reply default light --session "$(id login)" --open inbox-reply ;;
        transcript-search) shot transcript-search default light --session "$(id login)" --open "transcript-search:files" ;;
        ask-done) shot ask-done default light --session "$(id login)" --open ask-done ;;
        ask-in-chat) shot ask-in-chat default light --session "${askchat:?ASKCHAT=1 makes the chat it draws}" ;;
        ask-in-chat-dark) shot ask-in-chat default dark --session "${askchat:?ASKCHAT=1 makes the chat it draws}" ;;
        revert) shot revert default light --session "$(id login)" --open revert ;;
        # (⌘P's picker over a split window; the same window with its terminal Alt-dragged onto the chat's middle, swapped)
        pane-picker) shot pane-picker default light --session "$(id login)" --scene split-main:terminal:right --open pane-picker ;;
        pane-split) shot pane-split default light --session "$(id login)" --scene split-main:terminal:right ;;
        pane-snap) shot pane-snap default light --session "$(id login)" --scene split-main:terminal:right --open pane-move:terminal-1:chat:below ;;
        pane-swap) shot pane-swap default light --session "$(id login)" --scene split-main:terminal:right --open pane-move:terminal-1:chat ;;
        long) shot long default light --session "$(id long)" ;;
        *) target=${SHOT//\{login\}/$(id login)}
           shot "$(echo "$SHOT" | tr -c 'A-Za-z0-9_.\n-' '-' | cut -c1-40)" default light --session "$(id login)" --open "$target" ;;
    esac
    exit 0
fi
if [ "${SCENES:-}" = settings ]; then
    # (a fixture subscription beside the CLI default: a token account, which says its usage comes after a message)
    "$seed" --account "$BAUDE_RUNTIME_DIR/host.sock" || echo "no fixture account"
    # (SEEN=1: its limits as a turn said them five minutes ago, bars and "Last update" in place of the after-a-message line)
    [ -n "${SEEN:-}" ] && { "$seed" --seen "$BAUDE_RUNTIME_DIR/host.sock" "$sandbox/server" || echo "no fixture usage"; }
    # (Settings, its pages, the dialogs ☰ opens and ☰ itself: BaudeInternal#594)
    settings_scenes=(settings settings:subscriptions settings:dependencies settings:telemetry settings:access
                     changelog mesh feedback capture menu "bot-settings:$(id login)" "share:$(id login)" settings:operator settings:usage
                     waiting-for)
    # (ONLY: some of them; "{login}" there the seeded chat's id, as in "bot-settings:{login}")
    [ -n "${ONLY:-}" ] && read -r -a settings_scenes <<<"${ONLY//\{login\}/$(id login)}"
    for package in "" ${packages[@]+"${packages[@]}"}; do
        name=default
        if [ -n "$package" ]; then name=$(basename "$package" .baudetheme); name=${name%%-*}; fi
        for mode in ${MODES:-light dark}; do
            for scene in "${settings_scenes[@]}"; do
                shot "$(echo "$scene" | sed 's/:/-/' | cut -c1-30)" "$name" "$mode" \
                    --session "$(id login)" --open "$scene"
            done
        done
    done
    exit 0
fi
if [ "${SCENES:-}" = missing ]; then
    # (what Databases, Docker, Kubernetes and the Git page show without the program each needs)
    for mode in ${MODES:-light dark}; do
        for view in ${ONLY:-databases docker kube git}; do
            opened=(--open "$view"); [ "$view" = git ] && opened=(--page git)
            shot "missing-$view" default "$mode" --session "$(id login)" "${opened[@]}" &
            drawing+=($!)
        done
        wait "${drawing[@]}"
        drawing=()
    done
    exit 0
fi
if [ "${SCENES:-}" = restart-paused ]; then
    # (a restart held by a chat at work (SENDNOW=1), its dialog open and See Thread pressed: the chat, its restart still
    # paused; POINTER_BAUDE: what's pressed after, as the health light, beside the sidebar button)
    size=1250x760
    for mode in ${MODES:-light dark}; do
        BAUDE_POINTER="left@${SEE:?SENDNOW=1 SEE=X:Y, where See Thread is} up wait=1500 ${POINTER_BAUDE:-}" shot restart-paused default "$mode" \
            --session "$(id login)" --open waiting-for:restart --scene wait:6000
    done
    exit 0
fi
if [ "${SCENES:-}" = restart-toast ]; then
    # (Restart Daemon asked with a terminal open, which holds it: its toast, in Baude (☰ → Restart Daemon pressed) and
    # in Record. POINTER_BAUDE, POINTER_RECORD: something in it pressed after, as BAUDE_POINTER)
    size=1250x760
    asked="left@1229:23 up wait=300 left@1006:701 up wait=1000"
    mkdir -p "$sandbox/record"
    printf '{"records": [{"id": "scene0000001", "name": "Kitchen", "pages": {"Home": "Recipes and shopping."}}], "open": "scene0000001"}' >"$sandbox/record/records.json"
    for mode in ${MODES:-light dark}; do
        BAUDE_POINTER="$asked ${POINTER_BAUDE:-}" shot restart-toast default "$mode" --session "$(id login)" --scene split-main:terminal:right
        look=(--scene light); [ "$mode" = dark ] && look=(--dark)
        RECORD_ACT=restart-daemon BAUDE_POINTER=${POINTER_RECORD:-} RECORD_DATA="$sandbox/record" ${run[@]+"${run[@]}"} "${BAUDE_RECORD_BIN:-$target/record-gpui}" "${look[@]}" --notebook Kitchen \
            --scene terminal --snapshot "$out/record-restart-toast-$mode-gpui.png" --size "$size" \
            >"$out/record-restart-toast-$mode-gpui.log" 2>&1 </dev/null &
        app=$!
        limit "$app" "record-restart-toast $mode"
        wait "$app" 2>/dev/null && echo "drew record-restart-toast $mode" || echo "record-restart-toast $mode failed"
    done
    exit 0
fi
if [ "${SCENES:-}" = subagent-panes ]; then
    # (four subagents running in another chat, "Tidy the login code", the third over at once: those running in a grid
    # beside the open chat, as Meta lays them out; then the chat's own Subagents page, one open, its button in the header)
    printf '%s' '{"folders": {"proj": "projects/sessions-proj"}, "chats": [{"key": "tidy", "folder": "proj", "title": "Tidy the login code", "prompts": ["Look into it with SUBAGENTS"]}], "answers": {}}' >"$sandbox/tidy.json"
    tidy=$("$seed" "$BAUDE_RUNTIME_DIR/host.sock" "$sandbox/tidy.json" | sed -E 's/.*"tidy":"([^"]+)".*/\1/')
    pane() { printf '{"kind": "subagent", "subagent": "agent1_%s"%s}' "$1" "${2:-}"; }
    over=', "chat": "Tidy the login code"'
    grid='{"layout": {"column": [{"row": [{"pane": "chat"}, '$(pane 0)']}, {"row": ['$(pane 3)', '$(pane 2 "$over")']}]}}'
    for mode in ${MODES:-light dark}; do
        shot subagent-panes default "$mode" --session "$(id login)" --scene 'meta-tool:app_index:{"section": "subagents"}' \
            --scene "meta-tool:set_layout:$grid" --scene "wait:${WAIT:-6000}"
        shot subagent-page default "$mode" --session "$tidy" --page agents --scene open:agent1_0
        # (its prompt looked for, the first thing in a transcript opened at its newest)
        shot subagent-page-found default "$mode" --session "$tidy" --page agents --scene open:agent1_0 \
            --scene "find:say what you find" --scene find-earlier --scene "wait:${WAIT:-6000}"
    done
    exit 0
fi
if [ "${SCENES:-}" = panes ]; then
    # (the main area in panes, laid out by Meta's own set_layout: chat, browser, chat; rows in columns; one of them
    # undone; a layout that can't be, refused; the left bar and side panel beside them. Each tool's answer's in the log)
    row='{"layout": {"row": [{"pane": "chat"}, {"kind": "browser"}, {"kind": "chat", "chat": "Settings file format"}], "sizes": [2, 2, 1]}}'
    tree='{"layout": {"row": [{"column": [{"kind": "terminal"}, {"pane": "chat"}], "sizes": [1, 2]}, {"column": [{"kind": "chat", "chat": "Settings file format"}, {"kind": "chat"}]}]}}'
    for mode in ${MODES:-light dark}; do
        {
            shot panes-row default "$mode" --session "$(id login)" --scene "meta-tool:set_layout:$row" --scene "meta-tool:layout:{}"
            shot panes-focus default "$mode" --session "$(id login)" --panel --scene "split-main:chat:right:Settings file format"
            shot panes-tree default "$mode" --session "$(id login)" --panel --scene "meta-tool:set_layout:$tree"
        } &
        drawing+=($!)
    done
    kept='{"row": [{"pane": "chat"}, {"column": [{"kind": "chat", "chat": "'"$(id long)"'", "focused": true}, {"kind": "terminal"}]}]}'
    shot panes-restored default light --session "$(id login)" --scene "restore-layout:$kept"
    shot panes-undone default light --session "$(id login)" --scene "meta-tool:set_layout:$tree" --scene 'meta-tool:undo:{"action": "last"}' \
        --scene 'meta-tool:redo:{"action": "last"}' --scene 'meta-tool:set_layout:{"layout": {"row": [{"kind": "terminal"}]}}' \
        --scene 'meta-tool:undo:{"action": "last"}' --scene "meta-tool:layout:{}"
    wait "${drawing[@]}"
    exit 0
fi
if [ "${SCENES:-}" = meta-themes ]; then
    # (Meta's theme tools: a theme made and shown for a look, Settings left at Default; the look undone; the theme made
    # again in other colours while it's shown, then that undone; one installed from a folder; and one shown whose making
    # is undone. What each tool answered is in the log)
    colours() {  # window words inside frame
        printf '{"libadwaita": {"window_bg_color": {"$value": {"hex": "%s"}}, "window_fg_color": {"$value": {"hex": "%s"}}, "view_fg_color": {"$value": {"hex": "%s"}}, "view_bg_color": {"$value": {"hex": "%s"}}}, "baude": {"inside": {"$value": {"hex": "%s"}}, "frame": {"$value": {"hex": "%s"}}}}' "$1" "$2" "$2" "$3" "$3" "$4"
    }
    tokens() { printf '{"modifiers": {"theme": {"contexts": {"light": [%s], "dark": [%s]}}}}' "$1" "$2"; }
    sepia=$(tokens "$(colours '#fdf6e3' '#3b3225' '#fffaf0' '#eee0c0')" "$(colours '#2b2418' '#eadfc8' '#332b1d' '#1f1a11')")
    forest=$(tokens "$(colours '#e8f3e8' '#17301d' '#f6fbf6' '#cfe3cf')" "$(colours '#142018' '#d8ead9' '#1a2a1f' '#0e1811')")
    make="meta-tool:create_theme:{\"name\": \"Sepia\", \"tokens\": $sepia, \"css\": \".user-bubble { border-radius: 2px; }\"}"
    again="meta-tool:create_theme:{\"name\": \"Sepia\", \"tokens\": $forest}"
    look='meta-tool:preview_theme:{"name": "Sepia"}' undo='meta-tool:undo:{"action": "last"}'
    install="meta-tool:install_theme:{\"path\": \"$sandbox/themes/Forest\"}"
    mkdir -p "$sandbox/themes/Forest" && printf '%s' "$forest" >"$sandbox/themes/Forest/tokens.json"
    for mode in ${MODES:-light dark}; do
        for scene in ${ONLY:-shown undone remade remade-undone installed gone older-undone looks-undone}; do
            rm -rf "$XDG_DATA_HOME/baude/themes/Sepia" "$XDG_DATA_HOME/baude/themes/Forest"
            case $scene in
                shown) steps=("$make" "$look") ;;
                undone) steps=("$make" "$look" "$undo") ;;
                remade) steps=("$make" "$look" "$again") ;;
                remade-undone) steps=("$make" "$look" "$again" "$undo") ;;
                installed) steps=("$install" 'meta-tool:preview_theme:{"name": "Forest"}') ;;
                # (the first making undone: the second stays; two looks undone, the first one first: Settings' again)
                older-undone) steps=("$make" "$look" "$again" 'meta-tool:undo:{"action": "a1"}') ;;
                looks-undone) steps=("$make" "$install" "$look" 'meta-tool:preview_theme:{"name": "Forest"}' 'meta-tool:undo:{"action": "a3"}' 'meta-tool:undo:{"action": "a4"}') ;;
                gone) steps=("$make" "$look" 'meta-tool:undo:{"action": "a1"}' 'meta-tool:preview_theme:{"name": "Sepia"}') ;;
            esac
            args=(); for step in "${steps[@]}"; do args+=(--scene "$step"); done
            shot "meta-theme-$scene" default "$mode" --session "$(id login)" --open meta "${args[@]}" --scene "wait:${WAIT:-4000}"
        done
    done
    exit 0
fi
if [ "${SCENES:-}" = meta ]; then
    # (Meta's page: a command it asks to run, as one of Claude's models with Run commands on; a form it brought up and
    # filled in; who may use a host's shell, narrowed by it on one of two hosts (its widening refused, in the log); and
    # Record's own two forms, on a notebook of this scene's)
    mkdir -m 700 "$sandbox/den" && mkdir -p "$XDG_DATA_HOME/baude/network" "$sandbox/record"
    env XDG_STATE_HOME="$sandbox/den/state" BAUDE_RUNTIME_DIR="$sandbox/den" "$daemon" serve --no-menu-bar --name den \
        --state "$sandbox/den/server" --socket "$sandbox/den/host.sock" --exit-after-hours 0 >"$sandbox/den.log" 2>&1 </dev/null &
    pids+=($!)
    for _ in $(seq 100); do [ -S "$sandbox/den/host.sock" ] && break; sleep 0.2; done
    printf '{"servers": {"den": {"where": {"via": "unix", "path": "%s"}, "by_hand": true}}}' "$sandbox/den/host.sock" >"$XDG_DATA_HOME/baude/network/servers.json"
    records='{"records": [{"id": "scene0000001", "name": "Kitchen", "pages": {"Home": "Recipes and shopping.", "Recipes": "What we cook.", "Recipes:Bread": "Flour, water, salt."}}], "open": "scene0000001"}'
    for mode in ${MODES:-light dark}; do
        shot meta-ask default "$mode" --scene "meta:list the files"
        shot meta-form default "$mode" --open meta --scene 'meta-tool:open_form:{"form": "spawn_agent", "values": {"group": "Release", "prompt": "Write the release notes"}}'
        shot meta-access default "$mode" --open meta --scene 'meta-tool:app_index:{"section": "settings", "filter": "access_shell"}' \
            --scene 'meta-tool:set_setting:{"name": "access_shell", "value": "den: nobody"}' \
            --scene 'meta-tool:set_setting:{"name": "access_shell", "value": "den: everybody"}'
        shot meta-access-all default "$mode" --open meta --scene 'meta-tool:show:{"what": "setting:access_docker_read"}'
        # (NAME[+submit]:ARGS: that form up, and its button pressed)
        for form in 'new_page:{"form": "new_page", "values": {"name": "Pancakes", "under": "Recipes", "text": "Two eggs, milk and flour."}}' \
                    'new_notebook:{"form": "new_notebook", "values": {"name": "kitchen"}}' \
                    'new_page+submit:{"form": "new_page", "values": {"name": "Pancakes", "under": "Recipes", "text": "Two eggs, milk and flour."}}' \
                    'new_notebook+submit:{"form": "new_notebook", "values": {"name": "Garden"}}'; do
            name=record-${form%%:*}
            pressed=(); [[ $name = *+submit ]] && pressed=(--scene meta-tool:submit); name=${name/+submit/-made}
            printf '%s' "$records" >"$sandbox/record/records.json"
            look=(--scene light); [ "$mode" = dark ] && look=(--dark)
            shown=("${look[@]}" --notebook Kitchen --snapshot "$out/$name-default-$mode-gpui.png" --size 1250x760 --scene "meta-tool:open_form:${form#*:}" ${pressed[@]+"${pressed[@]}"})
            RECORD_DATA="$sandbox/record" ${run[@]+"${run[@]}"} "${BAUDE_RECORD_BIN:-$target/record-gpui}" "${shown[@]}" >"$out/$name-default-$mode-gpui.log" 2>&1 </dev/null \
                && echo "drew $name $mode" || echo "$name $mode failed"
        done
    done
    exit 0
fi
if [ "${SCENES:-}" = themes ]; then
    # (a theme's skin and scene: the main window with the sidebar and the side panel's shelf, the empty chat over the
    # scene, the Inbox, and a dialog over it all: BaudeInternal#608)
    for package in "" ${packages[@]+"${packages[@]}"}; do
        name=default
        if [ -n "$package" ]; then name=$(basename "$package" .baudetheme); name=${name%%-*}; fi
        for mode in ${MODES:-light dark}; do
            shot chat "$name" "$mode" --session "$(id login)" --panel
            shot empty "$name" "$mode"
            shot inbox "$name" "$mode" --open inbox
            shot settings "$name" "$mode" --session "$(id login)" --open settings
        done
    done
    exit 0
fi
package=
for mode in light dark; do
    shot chat default "$mode" --session "$(id login)" --panel
    shot empty default "$mode"
    shot long default "$mode" --session "$(id long)"
done
for package in ${packages[@]+"${packages[@]}"}; do
    name=$(basename "$package" .baudetheme)
    name=${name%%-*}
    for mode in light dark; do
        shot chat "$name" "$mode" --session "$(id login)" --panel
        shot empty "$name" "$mode"
    done
done
