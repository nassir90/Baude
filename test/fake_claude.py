"""A stand-in for `claude -p --input-format stream-json --output-format stream-json …`, worked by the words of the message
it's sent. Words in capitals are what it does, in order, each with its numbers; a message with none gets a short answer.

  SLOW 80        streams 80 words, 12 a second          FAST 2000     streams 2000 words as fast as they go
  TARDY          takes 1.5 s before it writes down what it was sent
  GROWTABLE 5000 a table of 5000 words at once, then 100 pieces more on its end, 12 a second (GROWTEXT, GROWLIST, GROWCODE)
  LONG 6         a Markdown answer of 6 sections        THINK 3       thinks for 3 s
  TABLE 40 20    a table of 40 columns and 20 rows      CODE rust     a block of code          PICTURE   reads a picture
  TOOLS 12       12 calls of every kind, quick          STEPS 40 0.05 40 commands 0.05 s each, taking in what's sent
  WORK 60        works for 60 s, saying a little (MINUTE is WORK 60)          SILENT 20   an open turn, nothing coming
  ASK, ASKEDIT, ASKMCP    asks permission for a command, an edit, an MCP tool; goes on once answered
  ASKSCRIPT      asks permission for a script of 60 lines
  ASKALONE       asks permission for a call it never told of
  DEAF 60        works for 60 s and doesn't heed a stop
  QUESTION       two questions with options             PLAN          a plan to approve
  ASKPERSON      an ask in the Inbox                    WEB           searches the web
  PUBLISH 2      publishes 2 artifacts, then says where an older one is
  AGENTS 3       3 subagents, at work side by side (AGENTS 3 20 2: for 20 s, and 2 more started by the first)
  APART 20       a subagent in the background, at work for 20 s whatever becomes of the turn
  AGENTFAILS     a subagent that reads two files and fails
  BACKGROUND 20 a task left running 20 s past the turn's end
  WAKEUP 600     asks to be woken in 600 s, as a /loop does
  SHELLS         five commands in the background, one ending well, one badly, one going on, one long with no description, one silent;
                 what they write is real, a line every 0.4 s, till they end or are stopped
  COMMITTED      says it committed on main, as Claude Code does             PUSHED    and that it pushed it
  READS 6        reads 6 large files, its context 8,000 tokens fuller after each, 0.7 s apart
  WEBQUOTED      searches the web for words in quotes, with links, bold and a long line in what's found
  RETRY          the API refuses twice, then goes on    FAIL          the turn ends in an API error
  BESIDE path 3  reads that JPEG beside a command that takes 3 s
  SHELF          reads four pictures, one of them twice, a film and a sound
  FAILSDUMB      the turn fails before a word is said, its result alone saying why
  TOOLONG        the turn ends as the prompt is too long
  SIGNEDOUT      the turn fails: its sign-in ran out
  LIMIT          a usage limit ends the turn            COMPACT       the conversation compacted
  FILL 210       it holds 210,000 tokens from then on: more than its model's 200,000 (Sonnet then takes 1,000,000)
  UNTRUSTED      says on stderr, as Claude Code does, that the folder's three rules are ignored till it's trusted
  NOAUTO         refuses Auto mode from then on
  APP show_groups {"groups": []}    calls a tool of the app's that started it (Meta's), a line each, by its MCP server
  TOOL mesh hosts {}                a tool of any MCP server it was started with, a line each
  please ask, please limit, please work 20    ASK, LIMIT, WORK 20 as another chat may say them (what it says in capitals isn't minded)
  READFILE /x/bell.wav          reads a file no model is shown, a line each
  SHELL mcp__mesh__hosts '{}'       a command run in its shell, a line each
  BROWSE 3       its browser's tools: opens a page, then presses and scrolls in it 3 times
  SAY words      answers with the rest of the message, as it is
  LOOKS 20       calls of its browser's and of a terminal, never run, then an open turn
  WRONG          half an answer, then broken Markdown   CRASH         the program dies mid-answer

Transcripts are kept in $CLAUDE_CONFIG_DIR/projects as claude keeps them. Every line it gets goes to $FAKE_CLAUDE_LOG.
"""
import base64, contextlib, json, os, queue, re, signal, socket, struct, subprocess, sys, threading, time, uuid, zlib
from datetime import datetime, timezone

ARGS = sys.argv[1:]
LEVELS = ["low", "medium", "high", "xhigh", "max"]
WORDS = ("the clock keeps the first time it read and never asks again so every hour the hands fall a little further behind "
         "what the tower says and nobody sees it until the evening train has gone").split()


def arg(flag, default=None):
    return ARGS[ARGS.index(flag) + 1] if flag in ARGS and ARGS.index(flag) + 1 < len(ARGS) else default


def stamp():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


def picture(w, h, a=(52, 101, 164), b=(26, 50, 90)):
    rows = b"".join(b"\0" + bytes(round(x + (y - x) * i / max(1, h - 1)) for x, y in zip(a, b)) * w for i in range(h))
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b"")


def words(n, start=0):
    out = []
    for i in range(n):
        w = WORDS[(start + i) % len(WORDS)]
        out.append(w.capitalize() if i % 23 == 0 else w)
        if i % 23 == 22:
            out[-1] += "."
        if i % 92 == 91:
            out[-1] += "\n\n"
    return out


class Stopped(Exception):
    pass


class Fake:
    def __init__(self):
        self.session = arg("--session-id") or arg("--resume") or str(uuid.uuid4())
        self.from_ = None
        if "--fork-session" in ARGS and arg("--resume"):
            self.from_, self.session = arg("--resume"), str(uuid.uuid4())
        self.model = arg("--model", "claude-opus-5-6")
        self.full = 0
        self.effort = arg("--effort", "medium")
        self.mode = {"manual": "default", None: "default"}.get(arg("--permission-mode"), arg("--permission-mode"))
        self.lines, self.n, self.last, self.took, self.next_turns = queue.Queue(), 0, None, [], []
        self.shells = {}  # what it left running, by task
        self.log = open(os.environ["FAKE_CLAUDE_LOG"], "a", buffering=1) if os.environ.get("FAKE_CLAUDE_LOG") else None
        config = os.environ.get("CLAUDE_CONFIG_DIR")
        self.folder = config and os.path.join(config, "projects", re.sub(r"[^A-Za-z0-9]", "-", os.getcwd()))
        self.lock = threading.Lock()
        if self.folder and "--no-session-persistence" not in ARGS:
            os.makedirs(self.folder, exist_ok=True)
            self.path = os.path.join(self.folder, self.session + ".jsonl")
            if self.from_ and os.path.exists(os.path.join(self.folder, self.from_ + ".jsonl")):
                with open(os.path.join(self.folder, self.from_ + ".jsonl"), "rb") as f, open(self.path, "ab") as t:
                    t.write(f.read())
        else:
            self.path = None

    # What goes out, and what's kept.
    def out(self, obj):
        with self.lock:
            sys.stdout.write(json.dumps(obj, separators=(",", ":")) + "\n")
            sys.stdout.flush()

    def branch(self):
        """The branch checked out where it runs, as Claude Code writes it with each row."""
        if not hasattr(self, "on"):
            self.on = "main"
            try:
                at = os.path.join(os.getcwd(), ".git")
                if os.path.isfile(at):
                    at = open(at).read().split(":", 1)[1].strip()
                self.on = open(os.path.join(at, "HEAD")).read().strip().replace("ref: refs/heads/", "")
            except (OSError, IndexError):
                pass
        return self.on

    def keep(self, kind, message=None, path=None, **more):
        path = path or self.path
        if not path:
            return
        row = {"parentUuid": self.last, "isSidechain": False, "type": kind, "uuid": more.pop("uuid", None) or str(uuid.uuid4()), "timestamp": stamp(),
               "sessionId": self.session, "cwd": os.getcwd(), "entrypoint": "sdk-cli", "version": "2.1.90", "gitBranch": self.branch()}
        if message is not None:
            row["message"] = message
        row.update(more)
        self.last = row["uuid"]
        with open(path, "a") as f:
            f.write(json.dumps(row, separators=(",", ":")) + "\n")

    def event(self, ev, parent=None):
        self.out({"type": "stream_event", "event": ev, "parent_tool_use_id": parent, "session_id": self.session, "uuid": str(uuid.uuid4())})

    def system(self, subtype, **more):
        self.out({"type": "system", "subtype": subtype, "session_id": self.session, "uuid": str(uuid.uuid4()), **more})

    # What comes in.
    def read(self):
        for line in sys.stdin:
            self.lines.put(line)
        self.lines.put("")

    def take(self, timeout=None):
        """The next line, or None; what can be answered at once is."""
        try:
            line = self.lines.get(timeout=timeout) if timeout is None or timeout > 0 else self.lines.get_nowait()
        except queue.Empty:
            return None
        if line == "":
            time.sleep(LINGERS)           # (one that takes its time to finish, or never does)
            os._exit(0)
        if self.log:
            self.log.write(line.rstrip("\n") + "\n")
        try:
            return json.loads(line)
        except ValueError:
            return {}

    def pause(self, seconds, step=None):
        """Lets seconds pass, answering what comes; a stop ends the turn."""
        end = time.monotonic() + seconds
        while True:
            left = end - time.monotonic()
            m = self.take(max(0, left))
            if m is None:
                return
            if m.get("type") == "control_request":
                self.control(m, step)
                if step and step.get("back"):
                    return
            elif m.get("type") == "user":
                self.took.append(m)
                self.keep("attachment", attachment={"type": "queued_command", "prompt": m["message"]["content"], "commandMode": "prompt",
                                                    "source_uuid": m.get("uuid"), "timestamp": stamp()})

    def answer(self, rid):
        while True:
            m = self.take()
            if m.get("type") == "control_response" and m["response"].get("request_id") == rid:
                return m["response"].get("response") or {}
            if m.get("type") == "control_request":
                try:
                    self.control(m, None)
                except Stopped:
                    self.out({"type": "control_cancel_request", "request_id": rid})
                    raise
            elif m.get("type") == "user":
                self.next_turns.append(m)

    def control(self, m, step=None):
        q, rid = m["request"], m["request_id"]
        sub, back = q.get("subtype"), {}
        if sub == "set_permission_mode" and q.get("mode") == "bypassPermissions" and not (
                self.mode == "bypassPermissions" or "--dangerously-skip-permissions" in ARGS or "--allow-dangerously-skip-permissions" in ARGS):
            return self.out({"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error":
                "Cannot set permission mode to bypassPermissions because the session was not launched with --dangerously-skip-permissions"}})
        if sub == "set_permission_mode" and q.get("mode") == "auto" and self.__dict__.get("no_auto"):
            return self.out({"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error": "Auto mode isn't available for this account"}})
        if sub == "initialize":
            back = {"commands": COMMANDS, "models": MODELS, "current_permission_mode": self.mode}
        elif sub == "set_model":
            self.model = q.get("model") or "opus"
        elif sub == "apply_flag_settings" and "effortLevel" in q.get("settings", {}):
            self.effort = q["settings"]["effortLevel"]
        elif sub == "get_settings":
            back = {"applied": {"model": self.model, "effort": self.effort}}
        elif sub == "get_context_usage":
            used = self.full or min(190000, 24000 + 1500 * self.n + self.__dict__.get("grown", 0))
            most = 1000000 if self.full and self.model == "sonnet" else 200000
            back = {"categories": [{"name": "System prompt", "tokens": 3000, "kind": "used"}, {"name": "System tools", "tokens": 17000, "kind": "used"},
                                   {"name": "Messages", "tokens": used - 20000, "kind": "used"}, {"name": "Free space", "tokens": max(0, most - used), "kind": "free"}],
                    "totalTokens": used, "maxTokens": most, "percentage": 100 * used // most}
        elif sub == "get_usage" and own("no_usage", False) != False:
            return self.out({"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error": "Usage can't be read now"}})
        elif sub == "get_usage":
            now = time.time()
            back = {"rate_limits": {"five_hour": {"utilization": 38, "resetsAt": now + 2.4 * 3600}, "seven_day": {"utilization": 64, "resetsAt": now + 3.2 * 86400}}}
            if own("only_limits", False): back["rate_limits"] = {}
            back["rate_limits"].update(own("more_limits.json", {}))
        elif sub == "background_tasks" and step is not None:
            back = {"backgrounded": True}
        elif sub == "rewind_conversation":
            rows = [json.loads(x) for x in open(self.path)] if self.path and os.path.exists(self.path) else []
            # (one sent mid-turn is kept as an attachment, by the uuid it was sent with)
            at = next((r for r in rows if q.get("target_message_uuid") in (r.get("uuid"), (r.get("attachment") or {}).get("source_uuid"))), None)
            if not at:
                return self.out({"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error": "No message found with that id"}})
            self.last = at.get("parentUuid")
            # (what filled it's taken back too)
            self.full = 0
            with open(self.path, "a") as f:
                f.write(json.dumps({"type": "last-prompt", "rewound": True, "leafUuid": self.last, "sessionId": self.session}) + "\n")
        elif sub == "stop_task" and q.get("task_id") in self.shells:
            self.shells[q["task_id"]].set()
        self.out({"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": back}})
        if sub == "set_permission_mode":
            self.mode = q.get("mode", "default")
            self.system("status", status=None, permissionMode=self.mode)
        elif sub == "rename_session":
            if self.path:
                with open(self.path, "a") as f:
                    f.write(json.dumps({"type": "custom-title", "customTitle": q.get("title"), "sessionId": self.session}) + "\n")
            self.system("session_title_changed", title=q.get("title"))
        elif sub == "initialize":
            self.system("init", cwd=os.getcwd(), model=self.model, tools=["Bash", "Read", "Edit", "Write", "Grep", "Glob", "Task", "WebSearch", "WebFetch"],
                        permissionMode=self.mode)
        elif sub == "interrupt" and not self.__dict__.get("deaf"):
            raise Stopped
        elif sub == "background_tasks" and step is not None:
            step["back"] = True

    # Pieces of a turn.
    def block(self, kind, pieces, wait, parent=None, path=None):
        """A text or thinking block streamed in pieces, wait s apart."""
        mid = "msg_" + uuid.uuid4().hex[:20]
        key = "thinking" if kind == "thinking" else "text"
        self.event({"type": "message_start", "message": {"id": mid, "type": "message", "role": "assistant", "model": self.model, "content": [], "usage": USAGE}}, parent)
        self.event({"type": "content_block_start", "index": 0, "content_block": {"type": key, key: "", **({"signature": ""} if key == "thinking" else {})}}, parent)
        said = ""
        try:
            for p in pieces:
                said += p
                self.event({"type": "content_block_delta", "index": 0, "delta": {"type": key + "_delta", key: p}}, parent)
                if wait or not self.lines.empty():
                    self.pause(wait)
        finally:
            if said:
                message = {"id": mid, "type": "message", "role": "assistant", "model": self.model, "stop_reason": None, "usage": USAGE,
                           "content": [{"type": key, key: said, **({"signature": "x"} if key == "thinking" else {})}]}
                self.keep("assistant", message, path)
        self.out({"type": "assistant", "parent_tool_use_id": parent, "session_id": self.session, "uuid": self.last, "message": message})
        self.event({"type": "content_block_stop", "index": 0}, parent)
        self.event({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": USAGE}, parent)
        self.event({"type": "message_stop"}, parent)

    def say(self, text, wait=0.02, parent=None, path=None):
        self.block("text", re.findall(r"\S+\s*|\s+", text), wait, parent, path)

    def call(self, name, given, parent=None, path=None, streamed=True):
        tid, mid = "toolu_" + uuid.uuid4().hex[:20], "msg_" + uuid.uuid4().hex[:20]
        if streamed:
            self.event({"type": "message_start", "message": {"id": mid, "type": "message", "role": "assistant", "model": self.model, "content": [], "usage": USAGE}}, parent)
            self.event({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": tid, "name": name, "input": {}}}, parent)
            whole = json.dumps(given)
            for at in range(0, len(whole), 40):
                self.event({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": whole[at:at + 40]}}, parent)
        message = {"id": mid, "type": "message", "role": "assistant", "model": self.model, "usage": USAGE,
                   "content": [{"type": "tool_use", "id": tid, "name": name, "input": given}]}
        self.keep("assistant", message, path)
        self.out({"type": "assistant", "parent_tool_use_id": parent, "session_id": self.session, "uuid": self.last, "message": message})
        if streamed:
            self.event({"type": "content_block_stop", "index": 0}, parent)
            self.event({"type": "message_stop"}, parent)
        return tid

    def back(self, tid, content, failed=False, parent=None, path=None):
        message = {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tid, "is_error": failed, "content": content}]}
        self.keep("user", message, path)
        self.out({"type": "user", "parent_tool_use_id": parent, "session_id": self.session, "uuid": self.last, "message": message})

    def allowed(self, name, given, tid):
        if self.mode == "bypassPermissions" or (self.mode == "acceptEdits" and name in ("Edit", "Write")):
            return {"behavior": "allow"}
        rid = "perm_" + uuid.uuid4().hex[:12]
        self.out({"type": "control_request", "request_id": rid, "request": {"subtype": "can_use_tool", "tool_name": name, "input": given, "tool_use_id": tid,
                  "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": name}], "behavior": "allow", "destination": "localSettings"}]}})
        return self.answer(rid)

    def ended(self, text="", subtype="success", failed=False, limit="allowed"):
        now = int(time.time())
        used = 1.0 if limit == "rejected" else float(os.environ.get("FAKE_CLAUDE_FIVE_HOUR", "0.42"))
        self.out({"type": "rate_limit_event", "session_id": self.session, "uuid": str(uuid.uuid4()), "rate_limit_info": {
            "status": limit, "resetsAt": now + 3 * 3600, "rateLimitType": "five_hour", "utilization": used, "overageStatus": "rejected", "isUsingOverage": False,
            "unifiedWindows": {"five_hour": {"utilization": used, "resetsAt": now + 3 * 3600, "status": limit},
                               "seven_day": {"utilization": 0.17, "resetsAt": now + 4 * 86400, "status": "allowed"}}}})
        self.out({"type": "result", "subtype": subtype, "is_error": failed, "session_id": self.session, "uuid": str(uuid.uuid4()), "result": text,
                  "total_cost_usd": 0.0125, "num_turns": 2, "duration_ms": 1500, "usage": {"input_tokens": 1000, "output_tokens": 50}})

    def error(self, text):
        message = {"id": "msg_" + uuid.uuid4().hex[:20], "type": "message", "role": "assistant", "model": "<synthetic>", "content": [{"type": "text", "text": text}]}
        self.keep("assistant", message, isApiErrorMessage=True)
        self.out({"type": "assistant", "parent_tool_use_id": None, "session_id": self.session, "uuid": self.last, "isApiErrorMessage": True, "message": message})

    # What the capitals do.
    def do_slow(self, n=80):
        self.block("text", [w + " " for w in words(n)], 1 / 12)

    def do_fast(self, n=2000):
        w = words(n)
        self.block("text", [" ".join(w[i:i + 8]) + " " for i in range(0, n, 8)], 0)

    def do_long(self, n=4):
        for i in range(n):
            self.say(f"## Part {i + 1} of {n}\n\n{' '.join(words(60, i * 7))}\n\n- one thing\n- **another**, in `code`\n  1. nested\n  2. twice\n\n"
                     f"```python\ndef part_{i}():\n    return {i}\n```\n\n| Name | Value |\n|---|---|\n| part | {i + 1} |\n| of | {n} |\n\n", 0.004)

    def do_growtext(self, n=1000): self.grow("text", n)
    def do_growlist(self, n=1000): self.grow("list", n)
    def do_growcode(self, n=1000): self.grow("code", n)
    def do_growtable(self, n=1000): self.grow("table", n)

    def grow(self, kind, n):
        w = [x.strip() for x in words(n + 700)]
        rows = [w[i:i + 10] for i in range(0, len(w), 10)]
        if kind == "table":
            lines = ["| One | Two | Three | Four | Five |\n|---|---|---|---|---|\n"] + ["| " + " | ".join(" ".join(r[i:i + 2]) for i in range(0, 10, 2)) + " |\n" for r in rows]
        elif kind == "code":
            lines = ["```rust\n"] + [f"let {'_'.join(r[:5])} = \"{' '.join(r[5:])}\";\n" for r in rows]
        elif kind == "list":
            lines = [f"{i + 1}. {' '.join(r)}\n" for i, r in enumerate(rows)]
        else:
            lines = [" ".join(r) + ("\n\n" if i % 6 == 5 else " ") for i, r in enumerate(rows)]
        cut = n // 10
        rest = "".join(lines[cut:])
        self.block("text", ["".join(lines[:cut])] + [rest[i:i + 9] for i in range(0, 900, 9)], 1 / 12)

    def do_think(self, n=3):
        self.block("thinking", [w + " " for w in words(int(n * 10))], 0.1)

    def do_table(self, cols=40, rows=20):
        head = "| " + " | ".join(f"Column {c + 1}" for c in range(cols)) + " |\n|" + "---|" * cols + "\n"
        self.block("text", ["Here it is:\n\n", head] + ["| " + " | ".join(f"r{r + 1}c{c + 1}" for c in range(cols)) + " |\n" for r in range(rows)], 0.01)

    def do_code(self):
        self.say("```rust\nfn main() {\n    let hands = [\"hour\", \"minute\"];\n    for hand in hands {\n        println!(\"{hand:>8}\");\n    }\n}\n```\n")

    def do_picture(self):
        t = self.call("Read", {"file_path": os.path.join(os.getcwd(), "docs/tower.png")})
        self.pause(0.1)
        self.back(t, [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": base64.b64encode(picture(640, 420)).decode()}}])

    def do_beside(self, path, seconds=3):
        """A picture read beside a command that takes a while: neither has its result till both have, as Claude Code sends them."""
        with open(path, "rb") as f:
            data = base64.b64encode(f.read()).decode()
        a = self.call("Bash", {"command": "sleep 50", "description": "Wait for the kiln"})
        b = self.call("Read", {"file_path": path})
        self.pause(float(seconds))
        self.back(a, "")
        self.back(b, [{"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": data}}])
        self.say("Seen.")

    def do_tools(self, n=12):
        here = os.getcwd()
        kinds = [("Read", {"file_path": f"{here}/clock.py"}, "     1\timport time\n     2\t\n     3\tdef now():\n     4\t    return time.time()", False),
                 ("Bash", {"command": "python3 -m pytest -q", "description": "Run the tests"}, "3 passed in 0.12s", False),
                 ("Grep", {"pattern": "now\\(", "path": here, "output_mode": "content"}, "clock.py:3:def now():", False),
                 ("Glob", {"pattern": "**/*.py"}, f"{here}/clock.py\n{here}/test_clock.py", False),
                 ("Edit", {"file_path": f"{here}/clock.py", "old_string": "    return time.time()", "new_string": "    return time.time() + OFFSET"}, "Updated.", False),
                 ("Bash", {"command": "ls /nowhere"}, "ls: /nowhere: No such file or directory", True),
                 ("mcp__mesh__search_chats", {"query": "clock"}, "[{\"title\": \"Fix the slow clock\"}]", False),
                 ("WebFetch", {"url": "https://example.com/clock", "prompt": "How do tower clocks keep time?"}, "With a pendulum.", False),
                 ("TodoWrite", {"todos": [{"content": "Read the clock", "status": "completed", "activeForm": "Reading"}, {"content": "Set it", "status": "in_progress", "activeForm": "Setting it"}]}, "Todos have been modified successfully.", False),
                 ("Write", {"file_path": f"{here}/notes.md", "content": "# Notes\n\nIt runs slow.\n"}, "File created.", False)]
        for i in range(n):
            name, given, said, failed = kinds[i % len(kinds)]
            t = self.call(name, given)
            self.pause(0.12)
            self.back(t, said, failed)

    def do_steps(self, n=40, each=0.05):
        for i in range(1, n + 1):
            sent = "".join(f" Also doing what you sent: {text_of(m)}." for m in self.took)
            self.took.clear()
            self.say(f"Step {i} of {n}.{sent}", 0)
            t, step = self.call("Bash", {"command": f"./build.sh --part {i}", "description": f"Build part {i}"}), {}
            self.pause(each, step)
            if step.get("back"):
                self.system("task_started", task_id=f"bg_{t}", tool_use_id=t, task_type="local_bash", description=f"Build part {i}")
                self.back(t, f"Command was manually backgrounded by user with ID: bg_{t}")
            else:
                self.back(t, f"part {i} built")

    def do_work(self, n=60):
        end, i = time.monotonic() + n, 0
        while time.monotonic() < end:
            i += 1
            self.say(" ".join(words(14, i * 5)) + ".", 0.05)
            t = self.call("Bash", {"command": f"make part-{i}", "description": f"Make part {i}"})
            self.pause(min(1.5, max(0, end - time.monotonic())))
            self.back(t, f"made part {i}")

    def do_minute(self):
        self.do_work(60)

    def do_fetch(self, n=20):
        t = self.call("WebFetch", {"url": "https://clocks.example/springs", "prompt": "What they weigh"})
        self.pause(n)
        self.back(t, "Two grams each.")

    def do_silent(self, n=20):
        self.pause(n)

    def do_shelf(self):
        """A run that reads four pictures, one of them twice, a film and a sound."""
        def read(name, back, failed=False):
            t = self.call("Read", {"file_path": os.path.join(os.getcwd(), "docs", name)})
            self.back(t, back, failed)
        def image(n):
            return [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": base64.b64encode(picture(300 + n, 200)).decode()}}]
        read("north.png", image(1))
        read("field.mp4", "A film, 1 s long.")
        read("north.png", image(1))
        read("bell.wav", "A sound, 2 s long.")
        read("south.png", image(2))
        read("gone.mp4", "File does not exist.", True)
        read("east.png", image(3))
        read("west.png", image(4))

    def asks(self, name, given, good, bad="Permission denied by user"):
        t = self.call(name, given)
        r = self.allowed(name, given, t)
        ok = r.get("behavior") == "allow"
        self.back(t, good if ok else r.get("message") or bad, not ok)
        self.say("Done, one file." if ok else "OK, skipped it.")

    def do_ask(self):
        self.say("I'll list the files.")
        self.asks("Bash", {"command": "ls -la", "description": "List the files"}, "total 8\nREADME.md")

    def do_committed(self):
        self.system("vcs_state_changed", kind="commit", branch="main", cwd=os.getcwd())
        self.say("It's committed.")

    def do_pushed(self):
        self.system("vcs_state_changed", kind="push", branch="main", cwd=os.getcwd())
        self.say("It's pushed.")

    def do_reads(self, n=6):
        for i in range(n):
            t = self.call("Read", {"file_path": f"{os.getcwd()}/log-{i}.txt"})
            self.pause(0.7)
            self.grown = self.__dict__.get("grown", 0) + 8000
            self.back(t, " ".join(words(200, i)))
            self.say(f"That was log {i}.")

    def do_webquoted(self):
        t = self.call("WebSearch", {"query": '"tower clock" OR "station clock" escapement'})
        self.pause(0.2)
        self.back(t, "A tower clock's **escapement** lets the train turn a tooth at a time ([Encyclopedia](https://example.com/escapement)). " + " ".join(words(60)) + "\n\n- [The station's](https://example.com/station)")

    def do_askscript(self):
        self.say("I'll run the whole of it.")
        self.asks("Bash", {"command": "\n".join(f'echo "step {i} of the lamp"' for i in range(1, 61))}, "step 60 of the lamp")

    def do_rmstar(self, home=0):
        """What the real one asks about even in Bypass: an rm of * after a cd, the home folder's removal."""
        rid, tid = "perm_" + uuid.uuid4().hex[:12], None
        given = {"command": "rm -rf ~" if home else "mkdir -p /tmp/n && cd /tmp/n && rm -f *; ls"}
        why = ("critical path: ~" if home else "'*': Claude Code can't follow the directory changes in this command, so it can't tell what that would remove")
        tid = self.call("Bash", given)
        self.out({"type": "control_request", "request_id": rid, "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": given, "tool_use_id": tid,
                  "permission_suggestions": [], "decision_reason": "Dangerous rm operation on " + why, "decision_reason_type": "safetyCheck"}})
        ok = self.answer(rid).get("behavior") == "allow"
        self.back(tid, "Nothing was run." if ok else "Permission denied by user", not ok)
        self.say("Cleared it." if ok else "OK, skipped it.")

    def do_askalone(self):
        r = self.allowed("Bash", {"command": "ls -la /srv", "description": "List what's served"}, "toolu_" + uuid.uuid4().hex[:20])
        self.say("Done, one file." if r.get("behavior") == "allow" else "OK, skipped it.")

    def do_deaf(self, n=60):
        self.deaf = True
        try:
            self.do_work(n)
        finally:
            self.deaf = False

    def do_askedit(self):
        self.asks("Edit", {"file_path": os.path.join(os.getcwd(), "clock.py"), "old_string": "def now():\n    return FIRST", "new_string": "def now():\n    return time.time()"}, f"The file {os.getcwd()}/clock.py has been updated successfully.")

    def do_askmcp(self):
        self.asks("mcp__github__create_pull_request", {"owner": "garden-dev", "repo": "clock", "title": "Read the time on every call", "head": "fix/now", "base": "main"}, "{\"number\": 12}")

    def app(self, method, params, wait=True, which="app"):
        """A request to one of the app's own MCP servers, started as claude does from --mcp-config."""
        kept = self.__dict__.setdefault("servers", {})
        if which not in kept:
            given = arg("--mcp-config") or "{}"
            servers = json.loads(given if given.lstrip().startswith("{") else open(given).read()).get("mcpServers", {})
            kept[which] = None
            if which in servers:
                x = servers[which]
                kept[which] = {"asked": 0, "p": subprocess.Popen([x["command"], *x.get("args", [])], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1, env={**os.environ, **x.get("env", {})})}
                self.app("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "claude-code", "version": "2.1.90"}}, which=which)
                self.app("notifications/initialized", {}, wait=False, which=which)
                kept[which]["tools"] = [t["name"] for t in self.app("tools/list", {}, which=which)["result"]["tools"]]
        server = kept[which]
        if not server:
            return {"error": {"message": f"No MCP server {which}"}}
        server["asked"] += 1
        server["p"].stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params, **({"id": server["asked"]} if wait else {})}) + "\n")
        while wait:
            line = server["p"].stdout.readline()
            if not line:
                return {"error": {"message": "The app went away"}}
            got = json.loads(line)
            if got.get("id") == server["asked"]:
                return got

    def tool(self, which, name, given):
        """A tool of one of the app's servers, called: what it said."""
        t = self.call(f"mcp__{which}__{name}", given)
        got = self.app("tools/call", {"name": name, "arguments": given}, which=which)
        if name not in ((self.servers.get(which) or {}).get("tools") or []):
            got = {"error": {"message": f"No such tool available: mcp__{which}__{name}"}}
        r = got.get("result") or {"content": [{"type": "text", "text": got["error"]["message"]}], "isError": True}
        self.back(t, r["content"], bool(r.get("isError")))
        return r

    def do_wakeup(self, n=600):
        self.back(self.call("ScheduleWakeup", {"delaySeconds": n, "reason": "the clock again", "prompt": "look again"}), f"Next wakeup scheduled in {n}s.")
        self.say("I'll look again later.")

    def do_app(self):
        """The message's next APP line: a tool of the app's, and what it's given."""
        name, given = self.apps.pop(0) if self.apps else ("app_index", '{"section": "settings"}')
        given = json.loads(given)
        r = self.tool("app", name, given)
        self.say(r["content"][0]["text"])

    def do_tool(self):
        """The message's next TOOL line: a tool of one of its servers, and what it's given."""
        which, name, given = self.tools.pop(0)
        self.say(self.tool(which, name, json.loads(given))["content"][0].get("text", "(a picture)")[:400])       # (all of it is in what the tool gave)

    def do_shell(self):
        """The message's next SHELL line, run as its Bash does."""
        command = self.commands.pop(0)
        # (SHELL [timeout 5000] …: with that argument beside the command)
        own = re.match(r"\[timeout (\d+)\] ", command)
        command = command[own.end():] if own else command
        # (SHELL [told Count them] …: one that took a while. Claude tells of its end just ahead of its result, its description for a summary)
        told = re.match(r"\[told ([^\]]+)\] ", command)
        command = command[told.end():] if told else command
        t = self.call("Bash", {"command": command, **({"timeout": int(own[1])} if own else {}), **({"description": told[1]} if told else {})})
        if told: self.system("task_started", task_id="b" + t[-6:], tool_use_id=t, task_type="local_bash", description=told[1], is_backgrounded=False)
        ran = subprocess.run(["/bin/sh", "-c", command], capture_output=True, text=True)
        if told: self.system("task_notification", task_id="b" + t[-6:], tool_use_id=t, status="completed", output_file="", summary=told[1])
        self.back(t, ran.stdout + ran.stderr, ran.returncode != 0)
        self.say(f"{ran.stdout}{ran.stderr}(exit {ran.returncode})")

    def do_browse(self, n=3):
        """Its browser's own tools: a page opened, then pressed, scrolled and dragged in, a second or so between them."""
        self.tool("emission", "navigate", {"url": "http://127.0.0.1/harbour"})
        for i in range(int(n)):
            self.tool("emission", "click", {"x": 90 + 40 * i, "y": 200 + 60 * i})
            self.pause(1)
            self.tool("emission", "scroll", {"x": 120, "y": 240, "dy": 120})
            self.pause(1)
        self.say("The harbour page has the lamps.")

    def do_looks(self, n=20):
        self.call("mcp__emission__navigate", {"url": "http://127.0.0.1/harbour"})
        self.call("mcp__multiplex__read_terminal", {"terminal": "4321.1"})
        self.pause(n)

    def do_question(self):
        questions = [{"question": "Where should each app's category be stored?", "header": "Store", "multiSelect": False, "options": [
                         {"label": "Org setting (Recommended)", "description": "Next to the org's default dock; admins assign them."},
                         {"label": "Client only", "description": "A constant for built-in apps; everything else under Other."},
                         {"label": "Inferred at install", "description": "A model call picks one from the name and description."}]},
                     {"question": "Which sections should fold?", "header": "Folding", "multiSelect": True, "options": [
                         {"label": "Docked", "description": "The apps pinned to the dock."}, {"label": "Uncategorised", "description": "Apps with no category."}]}]
        t = self.call("AskUserQuestion", {"questions": questions})
        r = self.allowed_question(questions, t)
        said = (r.get("updatedInput") or {}).get("answers") or {}
        ok = r.get("behavior") == "allow"
        self.back(t, "User has answered your questions: " + ", ".join(f"\"{q}\"=\"{a}\"" for q, a in said.items()) if ok else r.get("message") or "Dismissed", not ok)
        self.say("Going with " + "; ".join(map(str, said.values())) + "." if said else "Carrying on without answers.")

    def allowed_question(self, questions, tid):
        rid = "perm_" + uuid.uuid4().hex[:12]
        self.out({"type": "control_request", "request_id": rid, "request": {"subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": {"questions": questions}, "tool_use_id": tid}})
        return self.answer(rid)

    def do_plan(self):
        plan = "# Set the clock right\n\n1. Read the time on every call\n2. Drop the cached value\n3. Test the second call, not only the first\n"
        t = self.call("ExitPlanMode", {"plan": plan})
        r = self.allowed("ExitPlanMode", {"plan": plan}, t)
        ok = r.get("behavior") == "allow"
        self.back(t, "User has approved your plan." if ok else r.get("message") or "The user doesn't want to go ahead.", not ok)
        self.say("Starting on it." if ok else "I'll think again.")

    def do_askperson(self):
        given = {"title": "Release notes for 2.4", "buttons": ["Faster sync", "Offline first"], "body": "The release notes are drafted. A few things to settle:\n\n" + "\n".join(
            f"{i}. **{w}.** {' '.join(words(24, i * 3))}." for i, w in enumerate(["The headline", "The migration note", "Known issues", "Thanks", "Pictures", "Upgrade path", "Date"], 1)) + "\n\nPick a headline, or say what to change."}
        t = self.call("mcp__chat__ask_user", given)
        try:
            s = socket.socket(socket.AF_UNIX)
            s.settimeout(10)
            s.connect(os.environ["BAUDE_RUNTIME_DIR"] + "/host.sock")
            f = s.makefile("rw")
            f.write(json.dumps({"op": "hello", "client": "fake-claude", "as": self.session, "req": 0}) + "\n" + json.dumps(
                {"op": "inbox_raise", "session": self.session, "title": given["title"], "body": given["body"], "buttons": [{"label": b} for b in given["buttons"]], "req": 1}) + "\n")
            f.flush()
            m = next(m for m in map(json.loads, f) if m.get("req") == 1)
            self.back(t, json.dumps({"ask": m["ask"], "version": 1, "status": "waiting"}))
        except (OSError, KeyError, StopIteration) as e:
            self.back(t, f"the ask couldn't be raised: {e!r}", True)
        self.say("I've asked you in the Inbox.")

    def do_web(self):
        t = self.call("WebSearch", {"query": "tower clock escapement"})
        self.pause(0.2)
        self.back(t, "A tower clock's **escapement** lets the train turn a tooth at a time ([Encyclopedia](https://example.com/escapement)).")

    def do_publish(self, n=2):
        about = (("Lamp hours", "chart", "When each lamp was lit, by the week"), ("Harbour rota", "calendar", ""), ("Oil by the month", "table", "What's left in the store"))
        for i in range(n):
            title, icon, says = about[i % 3]
            path = f"/tmp/{title.lower().replace(' ', '-')}.html"
            t = self.call("Artifact", {"file_path": path, "title": title, "icon": icon, **({"description": says} if says else {})})
            self.pause(0.2)
            self.back(t, f'Published {path} at https://claude.ai/artifact/{self.session[:8]}-{i} (Version 1, version id v{i}) Icon: "{icon}".')
        self.say(f"Both are up. The older one is at https://claude.ai/artifact/{self.session[:8]}-old if you want it.")

    def do_agents(self, n=3, secs=0, nested=0):
        made = []
        def start(about, under=None):
            t = self.call("Task", {"description": about, "subagent_type": "general-purpose", "prompt": f"{about} and say what you find."}, *((under[0], under[3]) if under else ()))
            aid = "a" + uuid.uuid4().hex[:7]
            path = None
            if self.path:
                os.makedirs(self.path[:-6] + "/subagents", exist_ok=True)
                path = f"{self.path[:-6]}/subagents/agent-{aid}.jsonl"
                with open(path[:-6] + ".meta.json", "w") as f:
                    json.dump({"agentType": "general-purpose", "description": about, "toolUseId": t, **({"parentAgentId": under[1]} if under else {})}, f)
                self.keep("user", {"role": "user", "content": f"{about} and say what you find."}, path, isSidechain=True, agentId=aid)
            self.system("task_started", task_id=aid, tool_use_id=t, task_type="local_agent", subagent_type="general-purpose", description=about)
            made.append((t, aid, about, path, under))
        for i in range(n):
            start(["Read the clock", "Check the tests", "Look for other clocks", "Read the manual"][i % 4])
        for i in range(nested):
            start(["Count the teeth", "Oil the wheels"][i % 2], made[0])
        began, r = time.time(), 0
        while r < 3 or time.time() < began + secs:
            for t, aid, about, path, under in made:
                c = self.call("Read", {"file_path": f"{os.getcwd()}/part{r}.py"}, t, path, streamed=False)
                self.pause(0.15)
                self.back(c, f"     1\t# part {r}", False, t, path)
                self.system("task_progress", task_id=aid, tool_use_id=t, description=f"Reading part{r}.py", usage={"tool_uses": r + 1, "total_tokens": 900 * (r + 1), "duration_ms": int((time.time() - began) * 1000)})
            r += 1
        for t, aid, about, path, under in reversed(made):
            self.keep("assistant", {"id": "msg_" + aid, "role": "assistant", "model": self.model, "content": [{"type": "text", "text": f"{about}: nothing wrong there."}]}, path, isSidechain=True, agentId=aid)
            self.system("task_notification", task_id=aid, tool_use_id=t, status="completed", summary=f"Agent \"{about}\" completed")
            self.back(t, [{"type": "text", "text": f"{about}: nothing wrong there."}], False, *((under[0], under[3]) if under else ()))

    def do_apart(self, secs=20):
        about, t = "Sound the harbour", None
        t = self.call("Task", {"description": about, "subagent_type": "general-purpose", "prompt": f"{about} and say what you find.", "run_in_background": True})
        aid = "a" + uuid.uuid4().hex[:7]
        folder = self.path[:-6] + "/subagents"
        os.makedirs(folder, exist_ok=True)
        path = f"{folder}/agent-{aid}.jsonl"
        with open(path[:-6] + ".meta.json", "w") as f:
            json.dump({"agentType": "general-purpose", "description": about, "toolUseId": t}, f)
        self.system("task_started", task_id=aid, tool_use_id=t, task_type="local_agent", subagent_type="general-purpose", description=about)
        self.back(t, f"Async agent launched successfully. agentId: {aid}")
        stop, cwd = threading.Event(), os.getcwd()
        self.shells[aid] = stop

        def runs():
            """(Its rows are its own: the chat goes on writing beside it.)"""
            last = None

            def row(kind, message):
                nonlocal last
                r = {"parentUuid": last, "isSidechain": True, "agentId": aid, "type": kind, "uuid": str(uuid.uuid4()), "timestamp": stamp(), "sessionId": self.session, "cwd": cwd, "message": message}
                last = r["uuid"]
                with open(path, "a") as f:
                    f.write(json.dumps(r) + "\n")
            row("user", {"role": "user", "content": f"{about} and say what you find."})
            began, n = time.monotonic(), 0
            while time.monotonic() < began + secs and not stop.wait(0.5):
                n += 1
                row("assistant", {"id": f"msg_{aid}{n}", "role": "assistant", "model": self.model, "content": [{"type": "tool_use", "id": f"toolu_{aid}{n}", "name": "Read", "input": {"file_path": f"{cwd}/fathom{n}.py"}}]})
                row("user", {"role": "user", "content": [{"type": "tool_result", "tool_use_id": f"toolu_{aid}{n}", "content": f"     1\t# fathom {n}"}]})
                self.system("task_progress", task_id=aid, tool_use_id=t, description=f"Reading fathom{n}.py", usage={"tool_uses": n, "total_tokens": 900 * n, "duration_ms": int((time.monotonic() - began) * 1000)})
            self.shells.pop(aid, None)
            how = "killed" if stop.is_set() else "completed"
            row("assistant", {"id": "msg_" + aid, "role": "assistant", "model": self.model, "content": [{"type": "text", "text": "Nine fathoms by the wall."}]})
            summary = f"Agent \"{about}\" " + ("was stopped" if stop.is_set() else "completed")
            self.system("task_notification", task_id=aid, tool_use_id=t, status=how, summary=summary)
            self.keep("user", {"role": "user", "content": f"<task-notification>\n<task-id>{aid}</task-id>\n<tool-use-id>{t}</tool-use-id>\n<status>{how}</status>\n<summary>{summary}</summary>\n<result>Nine fathoms by the wall.</result>\n</task-notification>"})
        threading.Thread(target=runs, daemon=True).start()

    def do_agentfails(self):
        about, aid = "Count the oil", "a" + uuid.uuid4().hex[:7]
        t = self.call("Task", {"description": about, "subagent_type": "general-purpose", "prompt": f"{about} and say what's left."})
        path = None
        if self.path:
            os.makedirs(self.path[:-6] + "/subagents", exist_ok=True)
            path = f"{self.path[:-6]}/subagents/agent-{aid}.jsonl"
            with open(path[:-6] + ".meta.json", "w") as f:
                json.dump({"agentType": "general-purpose", "description": about, "toolUseId": t}, f)
            self.keep("user", {"role": "user", "content": f"{about} and say what's left."}, path, isSidechain=True, agentId=aid)
        self.system("task_started", task_id=aid, tool_use_id=t, task_type="local_agent", subagent_type="general-purpose", description=about)
        for r in range(2):
            c = self.call("Read", {"file_path": f"{os.getcwd()}/barrel{r}.txt"}, t, path, streamed=False)
            self.pause(0.15)
            self.back(c, "     1\tempty", False, t, path)
        self.system("task_notification", task_id=aid, tool_use_id=t, status="failed", summary=f"Agent \"{about}\" failed: no oil")
        self.back(t, [{"type": "text", "text": "Error: no oil in any barrel"}], True)
        self.say("It couldn't.")

    def do_background(self, n=20):
        self.shell("make watch", "Watch the build", "completed", n)
        self.say("Watching the build in the background.")

    def do_readfile(self):
        """The message's next READFILE line's file, none a model is shown: its Read says what it is."""
        path = self.files.pop(0)
        self.back(self.call("Read", {"file_path": path}), "Showing binary file of type " + ("audio/wav" if path.endswith(".wav") else "video/mp4"))

    def do_shells(self):
        self.shell("cargo test --workspace", "Run the tests", "completed", 3)
        self.shell("npm run build", "Build the site", "failed", 6)
        self.shell("tail -f server.log", "Watch the log")
        self.shell("for f in $(git ls-files '*.py'); do\n    # one at a time: two of them share a port\n    python3 -m pytest \"$f\" --maxfail=1 -q 2>&1 | tail -n 3\ndone && echo \"all of them\"", "", None)
        self.shell("sleep 600", "Hold the port", quiet=True)
        self.say("All five are running.")

    def shell(self, command, about, ending=None, s=0, quiet=False):
        """A command left running, whose output grows till it ends or is stopped."""
        task = "b" + uuid.uuid4().hex[:6]
        given = {"command": command, **({"description": about} if about else {}), "run_in_background": True}
        folder = os.path.join(os.path.dirname(os.environ.get("FAKE_CLAUDE_LOG") or "/tmp/x"), "tasks")
        os.makedirs(folder, exist_ok=True)
        path = f"{folder}/{task}.output"
        open(path, "w").close()
        t = self.call("Bash", given)
        self.system("task_started", task_id=task, tool_use_id=t, task_type="local_bash", description=about or command.split("\n")[0])
        self.back(t, f"Command running in background with ID: {task}. Output is being written to: {path}")
        stop = threading.Event()
        self.shells[task] = stop

        def runs():
            end, n = time.monotonic() + s, 0
            while ending is None or time.monotonic() < end:
                if stop.wait(0.4 if ending is None else min(0.4, max(0, end - time.monotonic()))):
                    return self.ended_task(task, t, about or command, "killed", path)
                n += 1
                if not quiet:
                    with open(path, "a") as f:
                        f.write(f"{n:4}  " + " ".join(words(4 + n * 7 % 23, n * 3)) + "\n")
            self.ended_task(task, t, about or command, ending, path)
        threading.Thread(target=runs, daemon=True).start()

    def ended_task(self, task, tid, about, status, path):
        self.shells.pop(task, None)
        summary = f"Background command \"{about}\" " + {"completed": "completed (exit code 0)", "failed": "failed with exit code 1"}.get(status, "was stopped")
        self.system("task_notification", task_id=task, tool_use_id=tid, status=status, summary=summary, output_file=path)
        self.keep("user", {"role": "user", "content": f"<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{tid}</tool-use-id>\n<output-file>{path}</output-file>\n"
                                                      f"<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>"})

    def do_retry(self):
        for i in (1, 2):
            self.system("api_retry", attempt=i, max_retries=10, error_status=529)
            self.pause(0.8)
        self.say("Through now.")

    def do_fail(self):
        self.say("Let me look at", 0.02)
        text = "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}"
        self.error(text)
        self.ended(text, "success", True)
        return True

    def do_failsdumb(self):
        self.ended("The model isn't served here", "success", True)
        return True

    def do_toolong(self):
        self.error("Prompt is too long")
        self.ended("Prompt is too long", "success", True)
        return True

    def do_signedout(self):
        text = "Failed to authenticate: this login reached its time limit and cannot be renewed. Run `claude auth login` to sign in again."
        self.error(text)
        self.ended(text, "success", True)
        return True

    def do_limit(self):
        text = "You've hit your 5-hour limit · resets " + datetime.fromtimestamp(time.time() + 3 * 3600).strftime("%-I:%M%p").lower() + " (Europe/Dublin)"
        self.error(text)
        self.ended(text, "success", True, "rejected")
        return True

    def do_untrusted(self):
        at = os.path.join(os.environ.get("CLAUDE_CONFIG_DIR") or os.path.expanduser("~"), ".claude.json")
        sys.stderr.write(f'Ignoring 3 permissions.allow entries from .claude/settings.json: this workspace has not been trusted. Run Claude Code interactively here once and accept '
                         f'the trust dialog, or set projects["{os.getcwd()}"].hasTrustDialogAccepted: true in {at}\n')
        sys.stderr.flush()
        self.say("Its rules aren't read.")

    def do_noauto(self):
        self.no_auto = True

    def do_fill(self, thousands=210):
        self.full = int(thousands * 1000)

    def do_compact(self):
        self.full = 0
        self.system("status", status="compacting")
        self.pause(1.2)
        meta = {"trigger": "manual", "pre_tokens": 167000, "post_tokens": 18000, "duration_ms": 1200}
        self.keep("system", subtype="compact_boundary", content="Conversation compacted", compactMetadata={"trigger": "manual", "preTokens": 167000, "postTokens": 18000, "durationMs": 1200})
        kept = self.last
        self.system("status", status=None, compact_result="success")
        self.system("compact_boundary", uuid=kept, compact_metadata=meta)
        summary = "This session is being continued from a previous conversation that ran out of context.\n\n1. The clock ran slow.\n2. The tests pass."
        self.keep("user", {"role": "user", "content": summary}, isCompactSummary=True, isVisibleInTranscriptOnly=True)
        # (as it streams one that comes mid-turn: made of blocks, and nothing but its words says what it is; the file marks it)
        self.out({"type": "user", "isSynthetic": True, "session_id": self.session, "uuid": self.last, "message": {"role": "user", "content": [{"type": "text", "text": summary}]}})

    def do_wrong(self):
        self.say("It's **nearly there, with a [link](https://example.com/un\n\n| a | b |\n|---|\n| 1 |\n\n```python\ndef unfinished(:\n    '''", 0.02)

    def do_crash(self):
        try:
            self.block("text", [w + " " for w in words(10)] + [None], 0.05)
        except TypeError:
            sys.stderr.write("claude: Killed\n")
            os._exit(137)

    def turn(self, m):
        text = text_of(m).split("\n\n<app_index>")[0]
        self.n += 1
        self.apps = re.findall(r"^APP (\w+) (\{.*\})$", text, re.M)
        self.tools = re.findall(r"^TOOL (\w+) (\w+) (\{.*\})$", text, re.M)
        self.commands = re.findall(r"^SHELL (.+)$", text, re.M)
        self.files = re.findall(r"^READFILE (.+)$", text, re.M)
        if "TARDY" in text: time.sleep(1.5)
        # (a prompt somebody else's program started it with says so in the transcript)
        self.keep("user", m["message"], uuid=m.get("uuid"), **({"turnOrigin": "peer"} if text.startswith("FROM OUTSIDE") else {}))
        aside = "--no-session-persistence" in ARGS
        if aside:
            text = text.rsplit("\n\n", 1)[-1]
        told = (text.startswith("<") or "\n<baude-" in text) and "task asks:" not in text       # (a task's question is worked by its words, as a person's)
        asked = text
        if told: text = " ".join(x.upper() for x in re.findall(r"\bplease (ask|limit|signedout|work \d+)\b", text))
        cues = [] if told and not text else [(name.lower(), [float(x) if "." in x else int(x) for x in nums.split()])
                                for name, nums in re.findall(r"\b([A-Z]{3,})\b((?: \d+(?:\.\d+)?\b)*)", text) if hasattr(self, "do_" + name.lower())]
        if not cues and "search the web" in text.lower():
            cues = [("web", [])]
        if " SAY " in f" {text}":
            self.say(text.split("SAY ", 1)[1].split("\n\n<app_index>", 1)[0], 0)
            self.ended("done")
            return
        if beside := re.search(r"\bBESIDE (\S+) (\d+)", text):
            self.do_beside(*beside.groups())
            self.ended("done")
            return
        try:
            over = False
            if aside:
                self.say("Side answer (" + (f"forked from {arg('--resume')}" if "--fork-session" in ARGS else "no context") + ") to: " + text)
            for name, nums in cues:
                over = getattr(self, "do_" + name)(*nums) or over
            if not cues and not aside:
                self.say(answered(asked))
            elif cues and not over and cues[-1][0] in ("tools", "steps", "agents", "work", "minute", "think", "silent", "web", "picture", "compact"):
                self.say("All done." if not self.took else f"All done, and {len(self.took)} more you sent taken in.")
            if not over:
                self.ended("side answer" if aside else "done")
        except Stopped:
            self.keep("user", {"role": "user", "content": [{"type": "text", "text": "[Request interrupted by user]"}]})
            self.out({"type": "user", "session_id": self.session, "uuid": self.last, "message": {"role": "user", "content": [{"type": "text", "text": "[Request interrupted by user]"}]}})
            self.ended("", "error_during_execution", True)
        self.took.clear()

    def distrusts(self):
        """As Claude does: the rules of a folder nobody has said it may trust are left out, and it says so as it starts."""
        rules = own_of(os.path.join(os.getcwd(), ".claude/settings.local.json"), {}).get("permissions", {}).get("allow", [])
        config = os.path.join(os.environ.get("CLAUDE_CONFIG_DIR") or os.path.expanduser("~"), ".claude.json")
        if rules and not own_of(config, {}).get("projects", {}).get(os.getcwd(), {}).get("hasTrustDialogAccepted"):
            sys.stderr.write(f'Ignoring {len(rules)} permissions.allow {"entry" if len(rules) == 1 else "entries"} from {os.getcwd()}/.claude/settings.local.json: this workspace has not been trusted. '
                             f'Run Claude Code interactively here once and accept the trust dialog, or set projects["{os.getcwd()}"].hasTrustDialogAccepted: true in {config}.\n')
            sys.stderr.flush()

    def run(self):
        self.distrusts()
        if self.log:
            self.log.write(f"START cwd={os.getcwd()} argv={json.dumps(ARGS)}\n")
        threading.Thread(target=self.read, daemon=True).start()
        while True:
            m = self.next_turns.pop(0) if self.next_turns else self.take()
            if m.get("type") == "control_request":
                try:
                    self.control(m)
                except Stopped:
                    pass
            elif m.get("type") == "user":
                self.turn(m)


def signal_reader():
    """Signal's reader: one part read, a decision for each name it's told Baude's rules found and for the words in *stars*."""
    part = sys.stdin.read()
    if os.environ.get("FAKE_CLAUDE_LOG"):
        with open(os.environ["FAKE_CLAUDE_LOG"], "a") as f:
            f.write("READER argv=" + json.dumps(ARGS) + "\nREADER part=" + json.dumps(part) + "\n")
    time.sleep(float(os.environ.get("FAKE_READER_S", "2")))
    said = [{"name": "the face module", "verdict": "link", "path": "clock/face.py", "line": 1, "role": "module", "kind": "file", "note": "the twelve numbers"},
            {"name": "Hand", "verdict": "link", "path": "clock/hands.py", "line": 4, "role": "class", "kind": "symbol", "note": "one hand"},
            {"name": "ghost", "verdict": "link", "path": "clock/ghost.py", "line": 3, "role": "function", "kind": "symbol"},
            {"name": "gears", "verdict": "not_in_code", "why": "proposed", "kind": "symbol", "note": "a module for the wheels"}]
    print(json.dumps({"type": "result", "is_error": False, "total_cost_usd": 0.021, "result": json.dumps({"decisions": [d for d in said if d["name"] in part]})}))


def answered(text):
    told = re.match(r"<(baude-inbox|baude-sender|task-notification|ci-monitor-event)", text.strip())
    if told:
        return "Taken in, thank you."
    return "You asked. The short answer is **yes**: read the time on every call, and the clock keeps up."


def text_of(m):
    c = m["message"]["content"]
    return c if isinstance(c, str) else " ".join(b.get("text", "") for b in c if b.get("type") == "text")


USAGE = {"input_tokens": 1000, "output_tokens": 50, "cache_read_input_tokens": 20000, "cache_creation_input_tokens": 0}
COMMANDS = [{"name": n, "description": d, "argumentHint": h, "builtin": b} for n, d, h, b in (
    ("clear", "Clear conversation", "", True), ("code-review", "Review the current diff", "", False), ("compact", "Compact conversation", "[what to keep]", True),
    ("context", "Show what fills the context", "", True), ("debug", "Enable debug logging", "[issue]", True), ("deep-research", "Fan-out web research", "", True),
    ("design", "Make a new Design artifact", "[what]", True), ("init", "Write a CLAUDE.md", "", True), ("review", "Review a pull request", "[number]", True))]
MODELS = [{"value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)", "supportsEffort": True, "supportedEffortLevels": LEVELS, "supportsFastMode": True},
          {"value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6", "supportsEffort": True, "supportedEffortLevels": LEVELS, "supportsFastMode": True},
          {"value": "sonnet", "resolvedModel": "claude-sonnet-5-5", "displayName": "Sonnet 5.5", "supportsEffort": True, "supportedEffortLevels": LEVELS[:4]},
          {"value": "claude-haiku-4-5", "resolvedModel": "claude-haiku-4-5", "displayName": "Haiku 4.5"}]

def own_of(path, none):
    with contextlib.suppress(OSError, ValueError):
        with open(path) as f:
            return json.load(f)
    return none


def own(name, none):
    """What a check put in that host's own Claude folder for it."""
    with contextlib.suppress(OSError):
        with open(os.path.join(os.environ.get("CLAUDE_CONFIG_DIR") or os.path.expanduser("~/.claude"), name)) as more:
            return json.load(more)
    return none

# How long a chat's agent takes to end once it's told to.
LINGERS = 0 if "--no-session-persistence" in ARGS else own("lingers", 0)

# A model only one host's Claude has.
MODELS += own("more_models.json", [])

if __name__ == "__main__":
    if "--version" in ARGS:
        print("2.1.90 (Claude Code)")
    elif ARGS[:2] == ["auth", "status"]:
        print(json.dumps({"loggedIn": True, "authMethod": "claude.ai", "email": "robin@example.com", "subscriptionType": "max"}))
    elif ARGS[:2] == ["auth", "logout"]:
        if os.environ.get("FAKE_CLAUDE_LOG"):
            open(os.environ["FAKE_CLAUDE_LOG"], "a").write("SIGNED OUT\n")
        print("Successfully logged out from your Anthropic account.")
    elif ARGS[:2] == ["auth", "login"]:
        # The page's code is anything but "wrong", which it asks for again.
        print("Opening browser to sign in…\nIf the browser didn't open, visit: https://sign-in.example/authorize?code=true", flush=True)
        for code in sys.stdin:
            if code.strip() != "wrong":
                sys.exit(0)
            print("Invalid code. Please make sure the full code was copied", flush=True)
        sys.exit(1)
    elif arg("--agent") == "signal-reader":
        signal_reader()
    elif "--input-format" in ARGS or "-p" in ARGS or "--print" in ARGS:
        if LINGERS:
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
        try:
            Fake().run()
        except BrokenPipeError:
            os._exit(0)
