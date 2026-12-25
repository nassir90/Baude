# What a chat's marked by, in Baude's chats and Record's: the prompt it was started with from outside, in its box, and a
# compaction's summary, its heading pinned at the top while it's read; and its code's long lines, wrapped or scrolled
# sideways (code*, cards*: a wrapped one's Wrap long lines was never switched, the others' is off). Run from rust/ with the
# snapshot-enabled apps and the daemon built. A long chat at its top as what's before is still coming (older*), read partway
# with the left bar shut after (place, record-place; *-wide: before it's shut), a window with no room for both bars
# (narrow*), and more tabs than fit (record-tabs*). Not among them unless asked for: a conversation of TURNS turns opened
# in Meta, measured (meta-open, record-meta-open: said in its log) or drawn (record-meta-long*). bash frontend-gpui/tests/chat-marks.sh TARGET/debug PICTURES [case…]
# Everything runs in a sandbox of its own, on chats written here.
set -eu
bin=$1 out=$2
shift 2
mkdir -p "$out"
if test -z "${CHAT_MARKS_CASE:-}"; then
    test $# -gt 0 || set -- start start-dark summary summary-dark lone list record-start record-start-dark record-summary record-summary-dark code code-wrapped cards cards-wrapped record-code record-code-wrapped code-dark code-dark-wrapped cards-dark cards-dark-wrapped items items-dark record-meta record-meta-dark record-meta-running record-meta-summary record-meta-summary-dark record-meta-find record-meta-find-folded record-notified older older-dark place-wide place narrow record-place-wide record-place record-tabs record-tabs-dark
    printf '%s\n' "$@" | xargs -P3 -I{} env CHAT_MARKS_CASE={} bash "$0" "$bin" "$out"
    exit
fi
case=$CHAT_MARKS_CASE
sandbox=$(cd /tmp && mktemp -d "$(pwd -P)/chat-marks.XXXXXX")
host=
trap 'test -z "$host" || kill "$host" 2>/dev/null; wait 2>/dev/null; python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)" "$sandbox"' EXIT
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1
export RECORD_DATA=$sandbox/records BAUDE_GH= GIT_CONFIG_GLOBAL=/dev/null
test "$HOME" = "$sandbox/home" || exit 1
case $bin in /*) ;; *) bin=$PWD/$bin ;; esac
export BAUDE_CLAUDE=$bin/fake-claude
trail=$HOME/projects/trail
mkdir -p "$trail" "$RECORD_DATA" "$XDG_CONFIG_HOME/baude" "$XDG_DATA_HOME" "$XDG_STATE_HOME/baude/run" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR" "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR"
case $case in *code|*code-dark|cards|cards-dark) settings='{"code_wrap": false}' ;; *) settings='{}' ;; esac
echo "$settings" > "$XDG_CONFIG_HOME/baude/settings.json"
marks=5e0c3f7a-1111-4111-8111-000000000001 lone=5e0c3f7a-1111-4111-8111-000000000002 code=5e0c3f7a-1111-4111-8111-000000000003 items=5e0c3f7a-1111-4111-8111-000000000004 long=5e0c3f7a-1111-4111-8111-000000000005
python3 - "$trail" "$CLAUDE_CONFIG_DIR" "$marks" "$lone" "$code" "$items" "$long" <<'PY'
import base64, json, os, re, struct, sys, zlib
from pathlib import Path
trail, claude, marks, lone, code, items, long_chat = Path(sys.argv[1]), Path(sys.argv[2]), *sys.argv[3:8]
def png(w, h):
    rows = b"".join(b"\0" + b"".join(bytes((200 - y * 90 // h, 215 - x * 60 // w, 170)) if y < h * .6 + 20 * ((x // 40) % 2) else bytes((90, 140, 90)) for x in range(w)) for y in range(h))
    part = lambda k, d: struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b"")
picture = dict(type="image", source=dict(type="base64", media_type="image/png", data=base64.b64encode(png(320, 200)).decode()))
stations = ["Weir", "Old mill", "Kiln Lane", "Ford", "Lock", "Heron Pool", "Beech Wood", "Chapel"]
prompt = "# Check the rain gauges\n\nThe trail's stations send a reading every 30 minutes. **Three went quiet last week.** For each one below, find its last reading and say why it stopped.\n\n" \
    + "\n".join(f"{i+1}. **{s}**: its log is `logs/{s.lower().replace(' ', '-')}.txt`, its battery was changed in the spring" for i, s in enumerate(stations)) \
    + "\n\nThen write what you found in `REPORT.md`, a table with a row for each station, and leave the gauges' settings as they are.\n\n> A station that sent nothing since Monday counts as quiet."
summary = "This session is being continued from a previous conversation that ran out of context.\n\n## What was asked\n\nFind why three of the trail's rain gauges stopped sending readings, and write it up.\n\n## What was found\n\n" \
    + "\n\n".join(f"### {s}\n\nIts log ends on Tuesday at 14:30. The battery reads 2.9 V, under the 3.1 V it needs to send, and the readings before it stopped were {i+3} mm and {i+5} mm. The card had room left, so nothing was lost: the readings kept on the gauge can be fetched by hand." for i, s in enumerate(stations)) \
    + "\n\n## What's left\n\n- Write `REPORT.md`\n- Check the Ford's clock" \
    + "\n\n<system-reminder><tools-used-before-summary>Read, Bash, Grep, mcp__mesh__hosts</tools-used-before-summary></system-reminder>"
long = "rsync --archive --compress --partial --exclude='*.tmp' --exclude='drafts/' ~/projects/trail/readings/ backup@station.example:/srv/trail/readings/2026/"
asked = f"This stops halfway:\n\n```bash\n{long}\n```\n\nWhat's wrong with it?"
answer = f"It has no `--timeout`, so a lost connection waits for ever. Run it with one:\n\n```bash\n# every reading since the spring, but nothing half written\n{long} --timeout=60\necho done\n```\n\n- Or keep trying until it's through:\n\n  ```python\n  while subprocess.run(['rsync', '--archive', '--partial', '--timeout=60', source, destination]).returncode != 0: time.sleep(30)\n  ```\n\n- Short lines stay as they are:\n\n  ```bash\n  ls readings\n  ```\n\n> The station's own copy:\n>\n> ```\n> 2026-06-01T10:30:00Z heron-pool rain=3.2mm battery=3.31V temperature=14.1C humidity=81% card=62% signal=-71dBm\n> ```\n\nIt picks up where it stopped."
steps = "Three things to do at the Ford:\n\n1. Fetch the readings by hand.\n\n   The card holds a month of them, so take them before the battery's changed.\n\n   ```bash\n   cp /Volumes/CARD/readings.csv readings/ford.csv\n   ```\n\n2. Change the battery. It should read at least 3.1 V:\n\n   | Battery | Reads | Sends |\n   |---|---|---|\n   | Old | 2.9 V | no |\n   | New | 3.6 V | yes |\n\n   > Keep the old one, it can be charged again.\n\n3. Set its clock:\n   - to UTC, not to local time\n     ```bash\n     gauge clock --set now --utc\n     ```\n   - then check it\n\n   Its light blinks twice when it's done.\n\nThe next reading comes within 30 minutes."
def rows(session, with_mark, about=None):
    n, at = [0], None
    def row(kind, **more):
        nonlocal at
        n[0] += 1
        uuid = f"00000000-0000-4000-8000-{n[0]:012d}"
        out = dict(type=kind, uuid=uuid, parentUuid=at, sessionId=session, cwd=str(trail), timestamp=f"2026-06-01T10:{n[0]:02d}:00.000Z", version="2.1.0", isSidechain=False, userType="external", **more)
        at = uuid
        return json.dumps(out) + "\n"
    user = lambda content, **more: row("user", message=dict(role="user", content=content), **more)
    said = lambda text: row("assistant", message=dict(role="assistant", id=f"msg{n[0]}", model="claude-opus-5-6", content=[dict(type="text", text=text)], stop_reason="end_turn", usage=dict(input_tokens=10, output_tokens=10)))
    if about:
        return "".join(user(asked) + said(answer) for asked, answer in about)
    out = user([dict(type="text", text=prompt), picture], turnOrigin="peer") + said("I'll read the logs first, then the batteries' readings.")
    if with_mark:
        out += row("system", subtype="compact_boundary", content="Conversation compacted", compactMetadata=dict(trigger="auto", preTokens=167000, postTokens=18000, durationMs=41000))
    return out + user(summary, isCompactSummary=True) + said("All three had flat batteries. The report's written.\n\n" + "\n".join(f"- **{s}**: read again this morning" for s in stations)) \
        + user("<system-reminder>The date is 1 June.</system-reminder>\n\nThanks. Before you stop:\n\n- check the Ford\n- then the Weir")
# Meta's: a question, two calls, an answer, over and over (opening_probe knows its first and last by their words)
def asks(session, turns):
    out, at = [], None
    def row(kind, uuid, message):
        nonlocal at
        out.append(json.dumps(dict(type=kind, uuid=uuid, parentUuid=at, sessionId=session, cwd=str(trail), timestamp="2026-06-01T10:00:00.000Z", version="2.1.0", isSidechain=False, userType="external", message=message)) + "\n")
        at = uuid
    for n in range(turns):
        says = lambda k, content, stop: row("assistant", f"00000000-0000-4000-8001-{n * 4 + k:012d}", dict(role="assistant", id=f"msg{n}-{k}", model="claude-opus-5-6", content=content, stop_reason=stop))
        row("user", f"00000000-0000-4000-8002-{n:012d}", dict(role="user", content=f"Question {n}{', the first question' if n == 0 else ''}: which of the garden notes are about watering?"))
        says(1, [dict(type="tool_use", id=f"call-{n}-{k}", name="Bash", input=dict(command=f"ls notes/{n}/{k}")) for k in range(2)], "tool_use")
        row("user", f"00000000-0000-4000-8003-{n:012d}", dict(role="user", content=[dict(type="tool_result", tool_use_id=f"call-{n}-{k}", content="beds.md\nseeds.md\nwatering.md\n" * 12) for k in range(2)]))
        says(2, [dict(type="text", text=f"Two of them, in folder {n}{', the last answer' if n == turns - 1 else ''}:\n\n- **watering.md**, what each bed needs in a dry week\n- **beds.md**, which names the beds by the tap\n\nThe others are about seeds.")], "end_turn")
    return "".join(out)
# (each answer one long paragraph, its sentences numbered: where it's read shows)
days = [(f"What did the gauges say on day {d}?", " ".join(f"({n}) At {stations[n % 8]} on day {d} the rain was {(d * n) % 13} mm by the evening, and the reading before it was {(d + n) % 9} mm." for n in range(1, 41))) for d in range(1, 121)]
folder = claude / "projects" / re.sub(r"[^A-Za-z0-9]", "-", str(trail))
folder.mkdir(parents=True)
(folder / f"{marks}.jsonl").write_text(rows(marks, True))
(folder / f"{lone}.jsonl").write_text(rows(lone, False))
(folder / f"{code}.jsonl").write_text(rows(code, False, [(asked, answer)]))
(folder / f"{items}.jsonl").write_text(rows(items, False, [("What's left to do at the Ford?", steps)]))
if "meta-open" in os.environ["CHAT_MARKS_CASE"] or "meta-long" in os.environ["CHAT_MARKS_CASE"]:
    turns = int(os.environ.get("TURNS", "2000"))
    (folder / f"{long_chat}.jsonl").write_text(asks(long_chat, turns))
else:
    (folder / f"{long_chat}.jsonl").write_text(rows(long_chat, False, days))
(trail / "long.jsonl").write_text(rows(long_chat, False, days[:6]))
(trail / "chat.jsonl").write_text(rows(marks, True))
(trail / "code.jsonl").write_text(rows(code, False, [(asked, answer)]))
pages = dict(Home="# Notes\n")
if "tabs" in os.environ["CHAT_MARKS_CASE"]:
    pages.update({s: f"# {s}\n\nThe gauge here sends every 30 minutes.\n" for s in stations + ["Rain by month", "Batteries", "Clocks", "Spare parts", "Who to ask"]})
record = dict(id="log", name="Field notes", pages=pages, page=list(pages)[-1], open=list(pages))
Path(os.environ["RECORD_DATA"], "records.json").write_text(json.dumps(dict(records=[record], notes="markdown", open="log")))
PY
cd "$trail"
draw() {
    "$@" >"$sandbox/check.log" 2>&1 || { tail -20 "$sandbox/check.log" "$sandbox/host.log" 2>/dev/null; exit 1; }
    cp "$sandbox/check.png" "$out/$case.png"
    cp "$sandbox/check.log" "$out/$case.log"
    echo "$case: drawn"
}
theme=light
case $case in *dark*) theme=dark ;; esac
serve() {
    "$bin/baude-daemon" serve --no-menu-bar --name studio --state "$sandbox/server" --socket "$BAUDE_RUNTIME_DIR/host.sock" \
        --exit-after-hours 0 >"$sandbox/host.log" 2>&1 </dev/null &
    host=$!
    for _ in $(seq 100); do test -S "$BAUDE_RUNTIME_DIR/host.sock" && break; sleep 0.1; done
}
case $case in
    meta-open*|record-meta-open*)
        serve
        app=frontend-gpui
        case $case in record*) app=record-gpui ;; esac
        "${APP_BIN:-$bin/$app}" --snapshot "$sandbox/check.png" --size 1000x700 --scene "meta-open:$long" >"$out/$case.log" 2>&1 || { tail -20 "$out/$case.log"; exit 1; }
        grep "^meta-open: " "$out/$case.log"
        exit
        ;;
    # (Record's Meta come back to after a restart, a long conversation: at its end; -up: BAUDE_POINTER's wheel up it;
    # -place: read ROWS rows from question PLACE before it)
    record-meta-long*)
        serve
        at=
        case $case in *place*) at=$(printf '@00000000-0000-4000-8002-%012d:%d' "${PLACE:-1000}" "${ROWS:-1}") ;; esac
        case $case in *up*) export BAUDE_POINTER="${POINTER:-850:300 wheel=900 wait=1500}" ;; esac
        draw "$bin/record-gpui" --snapshot "$sandbox/check.png" --size 1000x700 --scene "$theme" --scene "meta-back:$long$at" --scene wait:9000
        exit
        ;;
    # (Record's Meta, its conversation compacted: as it runs, done, its summary open and read past its heading)
    record-notified)
        # (Meta answers with Git in its page's place: what the desktop would have shown is said in the log)
        export FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1
        serve
        draw "$bin/record-gpui" --snapshot "$sandbox/check.png" --size 1000x700 --scene "$theme" --scene "meta-behind:COMPACT these notes" --scene wait:9000
        grep "^notification: Meta — compacted " "$sandbox/check.log" || { cat "$sandbox/check.log"; exit 1; }
        exit
        ;;
    record-meta*)
        export FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1
        case $case in *running*) export FAKE_COMPACT_S=60 ;; esac
        serve
        set -- --scene "meta:COMPACT these notes" --scene wait:9000
        case $case in *summary*) set -- "$@" --scene "meta-summary:${PAST:-150}" ;; *find-folded) set -- "$@" --scene "meta-find:settled" ;; *find) set -- "$@" --scene meta-summary:0 --scene "meta-find:settled" ;; esac
        draw "$bin/record-gpui" --snapshot "$sandbox/check.png" --size 1000x700 --scene "$theme" "$@"
        exit
        ;;
    record*)
        case $case in record-summary*) export RECORD_ACT=summary:${PAST:-700} ;; esac
        chat=chat
        case $case in record-code*) chat=code ;; record-place*) chat=long ;; esac
        case $case in
            record-tabs*)
                draw "$bin/record-gpui" --snapshot "$sandbox/check.png" --size 1000x500 --scene "$theme" --scene right-shut --scene wait:3000
                exit ;;
            record-place-wide) export BAUDE_POINTER="600:400 wheel=-1500 wait=500" ;;
            record-place) export BAUDE_POINTER="600:400 wheel=-1500 wait=500 key=f9 wait=1000" ;;
        esac
        # (narrow enough for the chat's lines to be another length with the bar shut)
        size=1000x800
        case $case in record-place*) size=760x800 ;; esac
        draw "$bin/record-gpui" --chat "$trail/$chat.jsonl" --snapshot "$sandbox/check.png" --size "$size" \
            --scene "$theme" --scene right-shut --scene wait:4000
        exit
        ;;
esac
id=$marks
serve
case $case in lone) id=$lone ;; code* | cards*) id=$code ;; items*) id=$items ;; older* | place* | narrow*) id=$long ;; esac
case $case in
    place-wide) export BAUDE_POINTER="600:400 wheel=300 wheel=300 wheel=300 wait=500" ;;
    place) export BAUDE_POINTER="600:400 wheel=300 wheel=300 wheel=300 wait=500 key=f9 wait=1000" ;;
    narrow*) export BAUDE_POINTER="left@${EDGE:-248}:500 400:500 700:500 up" ;;
esac
size=1100x800
case $case in narrow*) size=860x700 ;; place*) size=800x800 ;; esac
set -- --session "$id" --snapshot "$sandbox/check.png" --size "$size" "--$theme"
# (the chat's top for its prompt; past its mark for its summary)
case $case in start*) set -- "$@" --scene to-top:3 ;; code* | items* | place*) ;; older*) set -- "$@" --scene to-top:60 --scene older-after:60 ;; narrow*) set -- "$@" --panel ;; cards*) set -- "$@" --scene tools ;; list) set -- "$@" --scene "queued:And after that:

1. the Lock
2. the Chapel" ;; lone) set -- "$@" --scene "summary:${PAST:-0}" ;; *) set -- "$@" --scene "summary:${PAST:-700}" ;; esac
draw "$bin/frontend-gpui" "$@" --scene wait:4000
