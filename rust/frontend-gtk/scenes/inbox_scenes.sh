#!/usr/bin/env bash
# The Inbox's scenes (schema/ui Inbox.page, InboxAsk.page; tests/scenes_inbox.py's), drawn by the Python app, the gtk-rs
# app and the GPUI app from one sandboxed host process (scene_host.py: baude_headless serve, with the scenes' asks and
# chat states put in it by inbox_seed.py), in light and dark, under Default and each theme package given. Writes
# OUT/<scene>-<theme>-<mode>-{python,gtk,gpui}.png and side-by-side OUT/<scene>-<theme>-<mode>.png. Only the
# processes it starts are stopped. The same sandbox as scenes.sh: a throwaway HOME and XDG folders, no ssh, the fake
# claude.
#
#   rust/frontend-gtk/scenes/inbox_scenes.sh OUT [PACKAGE.baudetheme ...]
#
# BAUDE_GTK_BIN / BAUDE_GPUI_BIN: the Rust apps (either left out if it isn't there); SCENES: only these (space-separated);
# VK_ICD_FILENAMES: the Vulkan driver GPUI draws with under Xvfb (lavapipe if not given).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out=$(realpath -m "$1")
shift
packages=("$@")
gtk_bin=${BAUDE_GTK_BIN:-$root/rust/target/debug/frontend-gtk}
gpui_bin=${BAUDE_GPUI_BIN:-$root/rust/target/debug/frontend-gpui}
mkdir -p "$out"

sandbox=$(mktemp -d /tmp/baude-inbox-scenes.XXXXXX)
pids=()
cleanup() {
    cp "$sandbox/host.log" "$out/host.log" 2>/dev/null || true
    for pid in "${pids[@]}"; do kill -TERM -- "-$pid" 2>/dev/null || true; done
    sleep 1
    for pid in "${pids[@]}"; do kill -KILL -- "-$pid" 2>/dev/null || true; done
    rm -rf "$sandbox"
}
trap cleanup EXIT

export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_CLAUDE=$root/tests/fake_claude.py FAKE_CLAUDE_LOG=$sandbox/fake.log
export FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1
export BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_KEEP_FILING=0
export GSETTINGS_BACKEND=memory NO_AT_BRIDGE=1 GTK_A11Y=none
export GSK_RENDERER=${SCENE_GSK:-gl} LIBGL_ALWAYS_SOFTWARE=1
export VK_ICD_FILENAMES=${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/lvp_icd.json}
export BAUDE_SCENE_INJECT=$sandbox/inject
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME/baude" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR"
mkdir -m 700 -p "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
FAKE_ANSWERS=$(python3 -c 'import json, sys; print(json.dumps(json.load(open(sys.argv[1]))["answers"]))' \
    "$here/fixture.json")
export FAKE_ANSWERS

# Ongoing Feedback's GitHub: a fake gh (tests/fake_gh.py) with fixes_fixture's feedback in each state, and #12's
# images before and after where the host keeps them (tests/scenes_panels.py's fixes_tab)
printf '#!/bin/sh\nexec python3 "%s/tests/fake_gh.py" "$@"\n' "$root" >"$sandbox/fake-gh"
chmod +x "$sandbox/fake-gh"
python3 - "$root" "$sandbox/fake-gh.json" "$XDG_DATA_HOME/baude/fixes/shots/12/1" <<'PY'
import json, os, sys
sys.path[:0] = [sys.argv[1], os.path.join(sys.argv[1], "tests")]
import fixes_fixture
from PIL import Image, ImageDraw
json.dump(fixes_fixture.state("ADMIN", False), open(sys.argv[2], "w"))
os.makedirs(sys.argv[3], exist_ok=True)
for name, ring in (("1-before.png", None), ("1-after.png", (53, 132, 228))):
    im = Image.new("RGB", (600, 380), (250, 250, 250))
    d = ImageDraw.Draw(im)
    d.rectangle((0, 0, 150, 380), fill=(235, 235, 235))
    d.rounded_rectangle((180, 310, 580, 350), 10, fill=(255, 255, 255), outline=ring or (225, 225, 225), width=3 if ring else 1)
    im.save(os.path.join(sys.argv[3], name))
PY
export BAUDE_GH=$sandbox/fake-gh FAKE_GH_STATE=$sandbox/fake-gh.json FAKE_GH_SIGNED_IN=1
# the Shared notebook, as its host keeps it (state_dir/shared/docs: $XDG_DATA_HOME/baude/server): Home and two pages
mkdir -p "$XDG_DATA_HOME/baude/server/shared/docs/Projects"
cat >"$XDG_DATA_HOME/baude/server/shared/docs/Home.md" <<'MD'
# Shared

What every agent on every host is told of. Keep it short: link pages for the detail.

- **Releases** go out from `main` on Tuesdays; see [[Projects:Releases]].
- Ask before touching anything under `infra/`.
MD
cat >"$XDG_DATA_HOME/baude/server/shared/docs/Projects/Releases.md" <<'MD'
# Releases

1. Tag `main` as `vX.Y`.
2. Run the release task on lab-mac and wait for its ask.
3. Post the notes in #releases.
MD
cat >"$XDG_DATA_HOME/baude/server/shared/docs/Style.md" <<'MD'
# Style

Plain words, short sentences. Say what happened, not that something "went".
MD

display=:$((90 + RANDOM % 400))
setsid Xvfb "$display" -screen 0 1700x1100x24 -nolisten tcp >/dev/null 2>&1 &
pids+=($!)
export DISPLAY=$display
setsid python3 "$here/scene_host.py" "$root" serve --name lab-mac --no-menu-bar \
    --socket "$BAUDE_RUNTIME_DIR/host.sock" --exit-after-hours 0 >"$sandbox/host.log" 2>&1 </dev/null &
pids+=($!)
for _ in $(seq 100); do [ -S "$BAUDE_RUNTIME_DIR/host.sock" ] && break; sleep 0.2; done
python3 "$here/seed.py" "$root" "$BAUDE_RUNTIME_DIR/host.sock" "$here/fixture.json" >"$sandbox/ids.json"
proj=$HOME/projects/sessions-proj
size=1500x900

gpui_shot() {  # out.png [args]
    local png=$1 ready=$1.ready
    shift
    rm -f "$ready"
    BAUDE_READY_FILE=$ready setsid "$gpui_bin" "$@" >"${png%.png}.log" 2>&1 &
    local pid=$!
    # (nudged to draw: an idle Xvfb sends GPUI no event, so it never draws past its first frame)
    python3 "$here/gpui_grab.py" "$png" "$size" "$ready" "$pid" 4 || true
    kill -TERM -- "-$pid" 2>/dev/null || kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    rm -f "$ready"
}

shot() {  # scene theme mode page [--do ACTION ...]
    local scene=$1 theme=$2 mode=$3 page=$4 base
    shift 4
    base="$out/$scene-$theme-$mode"
    # (each scene from the Inbox as it first opens: Asks, no Bot or host picked; the apps keep them for next time)
    python3 -c 'import json, os, sys; p = sys.argv[1]
s = json.load(open(p)) if os.path.exists(p) else {}
[s.pop(k, None) for k in ("inbox_view", "inbox_bots", "inbox_hosts")]
os.makedirs(os.path.dirname(p), exist_ok=True); json.dump(s, open(p, "w"))' "$XDG_CONFIG_HOME/baude/settings.json"
    local seeded
    seeded=$(python3 "$here/inbox_seed.py" "$root" "$BAUDE_RUNTIME_DIR/host.sock" "$BAUDE_SCENE_INJECT" "$scene")
    page=$(python3 -c 'import json, sys; d = json.loads(sys.argv[1]); p = sys.argv[2]
for k, v in d["asks"].items(): p = p.replace("{" + k + "}", v)
for k, v in d["chats"].items(): p = p.replace("{" + k + "}", v)
print(p)' "$seeded" "$page")
    local chat=
    case $page in chat:*) chat=${page#chat:}; page= ;; esac
    local both=(--size "$size" --cwd "$proj")
    local theme_args=()
    [ "$theme" != default ] && theme_args=(--theme "$package")
    local python=("${both[@]}" "${theme_args[@]}") gtk=("${both[@]}" "${theme_args[@]}") gpui=("${both[@]}" "${theme_args[@]}")
    [ "$mode" = dark ] && { python+=(--dark); gtk+=(--dark); gpui+=(--dark); }
    [ "$mode" = light ] && gpui+=(--light)
    [ -n "$page" ] && { python+=(--page "$page"); gtk+=(--page "$page"); gpui+=(--page "$page"); }
    [ -n "$chat" ] && { python+=(--session "$chat"); gtk+=(--session "$chat"); gpui+=(--chat "$chat"); }
    python+=("$@")
    gtk+=("$@")
    for a in ${GTK_DO:-}; do gtk+=(--do "$a"); done  # (gtk-only actions, e.g. dump: its widget tree in the log)
    gpui+=("$@")
    timeout 120 dbus-run-session -- python3 "$here/python_shot.py" "$root" "$base-python.png" "${python[@]}" \
        >"$base-python.log" 2>&1 || { echo "python $scene $theme $mode failed:"; tail -5 "$base-python.log"; }
    if [ -x "$gtk_bin" ]; then
        timeout 120 dbus-run-session -- "$gtk_bin" --snapshot "$base-gtk.png" "${gtk[@]}" >"$base-gtk.log" 2>&1 ||
            { echo "gtk $scene $theme $mode failed:"; grep -m3 -A3 -E "panicked|Unknown option" "$base-gtk.log" || tail -3 "$base-gtk.log"; }
    fi
    if [ -x "$gpui_bin" ]; then
        gpui_shot "$base-gpui.png" "${gpui[@]}"
    fi
    local pics=()
    for app in python gtk gpui; do [ -f "$base-$app.png" ] && pics+=("$base-$app.png"); done
    [ "${#pics[@]}" -gt 0 ] && python3 "$here/sheet.py" "$base.png" "$scene · $theme · $mode" "${pics[@]}" || true
    echo "drew $scene $theme $mode"
}

# scene | page | what it does once up (tests/scenes_inbox.py's)
SCENE_LIST=(
    "inbox-row||"
    "inbox-list|inbox|"
    "inbox-search|inbox|search:logo"
    "inbox-bots-filter|inbox|bots-filter"
    "inbox-pictures|inbox|pictures"
    "inbox-dismissed|inbox|inbox-foot"
    "inbox-dismissed-open|inbox|dismissed-open"
    "inbox-markdown-bubble|inbox|dismissed-open"
    "inbox-stopped|inbox|"
    "inbox-warnings|inbox|"
    "inbox-waiting|inbox|"
    "inbox-pending-antigravity|inbox|"
    "inbox-pending-finished|inbox|"
    "inbox-running|inbox|"
    "inbox-previews-digest|inbox|"
    "inbox-previews-digest-opened|inbox|show-more"
    "inbox-previews-screens|inbox|"
    "inbox-previews-logo|inbox|"
    "inbox-ask|ask:{deploy}|"
    "inbox-ask-logo|ask:{logo}|"
    "inbox-ask-limit|ask:{limit}|"
    "inbox-ask-history|ask:{review}|history"
    "inbox-ask-route|ask:{deploy}|foot forward"
    "inbox-ask-proposal|ask:{limit}|"
    "inbox-ask-stopped|ask:{deploy}|"
    "inbox-ask-attached|ask:{deploy}|attach foot"
    "inbox-ask-tour|ask:{tour}|"
    "inbox-ask-logo-viewer|ask:{logo}|foot viewer"
    "inbox-ask-logo-viewer-next|ask:{logo}|foot viewer step"
    "inbox-chat-list|inbox|"
    "inbox-chat-ask|ask:{chat}|"
    "inbox-chat-ask-thread|ask:{chat}|"
    "chat-ask-reply|chat:{Speed up the tokenizer's hot loop}|reply"
    "chat-ask-replying|chat:{Speed up the tokenizer's hot loop}|replying"
    "inbox-chat-answered|chat:{Speed up the tokenizer's hot loop}|"
    "inbox-chat-stopped|ask:{chat}|"
    "feedback-ready|feedback|"
    "feedback-open|feedback|feedback:select:10"
    "feedback-working|feedback|feedback:select:11"
    "feedback-all|feedback|feedback:all feedback:select:7"
    "feedback-merge|feedback|feedback:merge"
    "shared-docs|shared|"
)

run_scenes() {  # theme
    local theme=$1 entry scene page acts mode
    for entry in "${SCENE_LIST[@]}"; do
        IFS='|' read -r scene page acts <<<"$entry"
        if [ -n "${SCENES:-}" ] && [[ " $SCENES " != *" $scene "* ]]; then continue; fi
        local dos=()
        for a in $acts; do dos+=(--do "$a"); done
        for mode in ${MODES:-light dark}; do
            shot "$scene" "$theme" "$mode" "$page" "${dos[@]}"
        done
    done
}

package=
[ -z "${NO_DEFAULT:-}" ] && run_scenes default  # (NO_DEFAULT: only the theme packages given)
for package in "${packages[@]}"; do
    name=$(basename "$package" .baudetheme)
    run_scenes "${name%%-*}"
done
