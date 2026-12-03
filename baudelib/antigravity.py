"""Google Antigravity's official ``agy acp`` agent as a Baude host process.

ACP is newline-delimited JSON-RPC over stdio.  This adapter deliberately leaves
file and terminal capabilities with agy; Baude only handles its permission
requests and renders its events.  Sign in with ``agy acp --login`` first.
"""
from collections import deque
import hashlib
import itertools
import json
import os
import re
import signal
import subprocess
import threading
import time
import uuid

from baudelib.claude import ClaudeProc
from baudelib.models import ANTIGRAVITY_NATIVE, antigravity_choices, antigravity_exe
from baudelib import accounts, toolnames


def content_blocks(content):
    if isinstance(content, str):
        return [{"type": "text", "text": content}]
    blocks = []
    for block in content:
        if block.get("type") == "text":
            blocks.append({"type": "text", "text": block.get("text") or ""})
        elif block.get("type") == "image":
            source = block.get("source") or {}
            if source.get("type") != "base64":
                raise ValueError("Antigravity images must contain base64 data")
            blocks.append({"type": "image", "mimeType": source.get("media_type") or "image/png",
                           "data": source.get("data")})
        else:
            raise ValueError(f"Antigravity cannot send a {block.get('type')} attachment")
    return blocks


def model_options(config):
    option = next((o for o in config or () if o.get("id") == "model" and o.get("type") == "select"), None)
    return antigravity_choices(option.get("options") or []) if option else []


def supported_version(value):
    """agy 1.5.1 is the first release that serves non-allowlisted ACP clients."""
    match = re.match(r"^(?:v|agy_acp_server_)?(\d+)\.(\d+)\.(\d+)", value or "")
    return match is None or tuple(map(int, match.groups())) >= (1, 5, 1)


_WEB_SEARCH_NAMES = frozenset({"search_web", "web_search", "websearch", "search web", "search the web",
                               "web search", "google_web_search"})


# (agy's word that its subscription's quota is used up, said as a reply of the model's, its turn ending as any does:
# "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h50m55s.")
QUOTA_SAID = re.compile(r"quota reached\b[^\n]*?\bResets in\s+(?:(?P<h>\d+)h)?\s*(?:(?P<m>\d+)m)?\s*(?:(?P<s>\d+)s)?",
                        re.I)


def quota_reset(text, now=None):
    """When the quota agy's reply says is used up resets (seconds since 1970), or None if it doesn't say one is: its
    quota notice ("… quota reached … Resets in 3h50m55s"), the whole of what it said or the end of it."""
    m = QUOTA_SAID.search(text or "") if isinstance(text, str) else None
    if m is None or not any(m.group(k) for k in ("h", "m", "s")):
        return None
    return (time.time() if now is None else now) + int(m["h"] or 0) * 3600 + int(m["m"] or 0) * 60 + int(m["s"] or 0)


def normalize_tool(update):
    """Map an ACP tool_call or request_permission object to Baude's canonical (name, input): its title says what the
    call does (a whole command, "File notes.txt"), so the name is the tool its arguments and kind say it is."""
    title = update.get("title") or "Antigravity tool"
    inp = update.get("rawInput") or {}
    inp = dict(inp) if isinstance(inp, dict) else {"input": inp}
    if title.strip().lower() in _WEB_SEARCH_NAMES:
        return "WebSearch", inp
    return toolnames.normalize_call(title, inp, update.get("kind"), titled=True)


def _tool_output(update):
    parts = []
    for part in update.get("content") or ():
        if not isinstance(part, dict):
            continue
        inner = part.get("content")
        if isinstance(inner, dict) and isinstance(inner.get("text"), str) and inner["text"]:
            parts.append(inner["text"])
        elif isinstance(part.get("text"), str) and part["text"]:
            parts.append(part["text"])
    output = "\n".join(parts)
    if not output and update.get("rawOutput") is not None:
        raw = update["rawOutput"]
        output = raw if isinstance(raw, str) else json.dumps(raw, ensure_ascii=False, indent=2)
    return output


_ISOLATION_KEYS = (
    "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
    "ANTIGRAVITY_CREDENTIAL_SCOPE",
    "ANTIGRAVITY_GEMINI_DIR",
    "ANTIGRAVITY_APP_DATA_DIR",
    "JETSKI_OAUTH_TOKEN",
    "GEMINI_API_KEY",
    "AGY_ADC_AUTH",
)


def resolve_home(profile=""):
    """Canonical isolated Gemini directory for a named account (or BAUDE_ANTIGRAVITY_HOME), or None for CLI default."""
    home = accounts.antigravity_home(profile) if profile else os.environ.get("BAUDE_ANTIGRAVITY_HOME")
    return os.path.realpath(os.path.expanduser(home)) if home else None


def credential_scope(home):
    """Stable per-directory credential scope so isolated accounts never share or touch default agy CLI credentials."""
    real = os.path.realpath(os.path.expanduser(home))
    return "baude-" + hashlib.sha256(real.encode("utf-8")).hexdigest()[:16]


def launch_spec(exe=None, home=None, env=None, login=False):
    """(argv, env) for running ``agy acp`` (or ``agy acp --login``) with strict per-account credential isolation.

    An isolated ``home`` always forces file-backed token storage inside its own
    ``--gemini-dir`` plus a directory-scoped ``ANTIGRAVITY_CREDENTIAL_SCOPE``,
    so named Baude logins and chats never read or overwrite the default ``agy``
    CLI keychain login or another named account.  ``home=None`` clears those
    overrides so the CLI default uses its native sign-in.
    """
    args = [exe or antigravity_exe() or "agy", "acp"]
    base = os.environ | (env or {})
    child_env = {k: v for k, v in base.items() if k not in _ISOLATION_KEYS}
    if home:
        real = os.path.realpath(os.path.expanduser(home))
        args += ["--gemini-dir", real, "--app-data-dir", "antigravity-acp"]
        child_env["AGY_CLI_FORCE_FILE_TOKEN_STORAGE"] = "1"
        child_env["ANTIGRAVITY_CREDENTIAL_SCOPE"] = credential_scope(real)
    if login:
        args.append("--login")
    return args, child_env


def brain_dir(home=None):
    """Where agy keeps its conversations (each in brain/<id>/, its subagents' among them): an account's isolated
    Gemini directory's (home: run with --app-data-dir antigravity-acp), else the CLI's own sign-in's."""
    if home:
        return os.path.join(os.path.realpath(os.path.expanduser(home)), "antigravity-acp", "brain")
    return os.path.join(os.path.expanduser("~/.gemini"), "antigravity-cli", "brain")


def _arg(value):
    """One of a step's tool call's arguments, as agy writes them (JSON-encoded again: '"/tmp/a.txt"'), decoded."""
    if isinstance(value, str):
        try:
            return json.loads(value)
        except ValueError:
            return value
    return value


class Subagents:
    """agy's subagents, which it doesn't tell over ACP past the call that starts one (invoke_subagent: an Agent card),
    followed in its own records instead and told as Claude Code tells its own (BaudeInternal#341): task_started for
    the call (a local_agent: a row in the side panel's Subagents), then each of the subagent's steps as a message of
    its (parent_tool_use_id: the call's id), and task_notification once it's sent its report back (its summary). Its
    conversation's found in the parent's brain/<id>/.system_generated/subagents/*.json (its role, its id), its steps
    read from brain/<its id>/.system_generated/logs/transcript.jsonl as they're written, on a thread of its own."""

    POLL_S = 1.0

    def __init__(self, proc, brain):
        self.proc, self.brain = proc, brain
        self.calls = {}  # tool call id -> {task, role, since, conv, offset, tools: [ids waiting for results], done}
        self.taken = set()  # (subagent conversations matched to a call)
        self.lock = threading.Lock()
        self.thread, self.stopped = None, threading.Event()

    def started(self, tool_id, inp):
        task = f"agy-{tool_id}"
        with self.lock:
            self.calls[tool_id] = {"task": task, "role": inp.get("description") or "", "since": time.time(),
                                   "conv": None, "offset": 0, "tools": [], "done": False}
            if self.thread is None:
                self.thread = threading.Thread(target=self._watch, daemon=True, name="agy-subagents")
                self.thread.start()
        self.proc.emit("system", subtype="task_started", task_id=task, tool_use_id=tool_id, task_type="local_agent",
                       description=inp.get("description") or "Subagent",
                       **({"subagent_type": inp["subagent_type"]} if inp.get("subagent_type") else {}),
                       **({"prompt": inp["prompt"]} if isinstance(inp.get("prompt"), str) else {}))

    def stop(self):
        self.stopped.set()

    def _watch(self):
        while not self.stopped.wait(self.POLL_S):
            with self.lock:
                open_calls = [(k, c) for k, c in self.calls.items() if not c["done"]]
            if not open_calls:
                continue
            for tool_id, call in open_calls:
                try:
                    if call["conv"] is None:
                        call["conv"] = self._find(call)
                    if call["conv"] is not None:
                        self._read(tool_id, call)
                except (OSError, ValueError) as e:  # (its records not there, or half written: looked at again)
                    self.proc.log_error(f"agy subagent {tool_id}: {e}") if hasattr(self.proc, "log_error") else None

    def _find(self, call):
        """The subagent conversation a call started: the parent's newest subagent record, of the call's role, made
        since it was called (a little before: clocks), that no other call has."""
        thread = self.proc.thread
        if not thread:
            return None
        folder = os.path.join(self.brain, thread, ".system_generated", "subagents")
        found = []
        try:
            names = os.listdir(folder)
        except OSError:
            return None
        for name in names:
            if not name.endswith(".json"):
                continue
            path = os.path.join(folder, name)
            try:
                with open(path, encoding="utf-8") as f:
                    rec = json.load(f)
                made = os.path.getmtime(path)
            except (OSError, ValueError):
                continue
            conv = rec.get("conversationId")
            role = (rec.get("subagentDescriptor") or {}).get("role") or ""
            if isinstance(conv, str) and conv not in self.taken and made >= call["since"] - 5 and \
                    (not call["role"] or role == call["role"]):
                found.append((made, conv))
        if not found:
            return None
        conv = min(found)[1]  # (the first made since: calls are matched in the order they're made)
        self.taken.add(conv)
        return conv

    def _read(self, tool_id, call):
        path = os.path.join(self.brain, call["conv"], ".system_generated", "logs", "transcript.jsonl")
        try:
            with open(path, "rb") as f:
                f.seek(call["offset"])
                data = f.read()
        except FileNotFoundError:
            return
        end = data.rfind(b"\n")
        if end < 0:
            return
        call["offset"] += end + 1
        for line in data[:end].splitlines():
            try:
                step = json.loads(line)
            except ValueError:
                continue
            if isinstance(step, dict):
                self._step(tool_id, call, step)

    def _step(self, tool_id, call, step):
        """One of a subagent's steps, told as its message: the model's words and tool calls (PLANNER_RESPONSE), a
        tool's result (the GENERIC step after it), and its report sent back (send_message: its summary, the task
        over). What the system says to it (its prompt, reminders) isn't: its prompt's at the top already."""
        kind, at = step.get("type"), step.get("step_index")
        emit = self.proc.emit
        if kind == "PLANNER_RESPONSE":
            content = []
            if isinstance(step.get("content"), str) and step["content"].strip():
                content.append({"type": "text", "text": step["content"]})
            for i, tc in enumerate(step.get("tool_calls") or []):
                if not isinstance(tc, dict):
                    continue
                args = tc.get("args") if isinstance(tc.get("args"), dict) else {}
                args = {k: _arg(v) for k, v in args.items()}
                raw = tc.get("name") or "tool"
                if raw == "send_message" and isinstance(args.get("Message"), str):
                    call["report"] = args["Message"]
                name, inp = toolnames.normalize_call(raw, args, None, titled=True) if raw != "send_message" \
                    else ("SendMessage", {"message": args.get("Message"), "to": args.get("Recipient")})
                cid = f"{tool_id}:{at}:{i}"
                call["tools"].append(cid)
                content.append({"type": "tool_use", "id": cid, "name": name, "input": inp})
            if content:
                emit("assistant", parent_tool_use_id=tool_id,
                     message={"id": f"{tool_id}:{at}", "role": "assistant", "content": content})
        elif kind == "GENERIC" and call["tools"]:
            cid = call["tools"].pop(0)
            text = step.get("error") if step.get("status") == "ERROR" else step.get("content")
            emit("user", parent_tool_use_id=tool_id, message={"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": cid, "content": str(text or "")[-32_000:],
                 "is_error": step.get("status") == "ERROR"}]})
            if call.get("report") is not None and not call["tools"]:
                self._over(tool_id, call)

    def _over(self, tool_id, call, status="completed"):
        with self.lock:
            if call["done"]:
                return
            call["done"] = True
        self.proc.emit("system", subtype="task_notification", task_id=call["task"], tool_use_id=tool_id,
                       status=status, **({"summary": call["report"]} if call.get("report") else {}))


def mcp_servers(servers):
    """Convert agent_tools's {name: {command, args, env}} dict into ACP's McpServerStdio list."""
    out = []
    for name, entry in (servers or {}).items():
        if not isinstance(entry, dict) or not entry.get("command"):
            continue
        env = entry.get("env") or {}
        out.append({
            "name": name,
            "command": entry["command"],
            "args": list(entry.get("args") or ()),
            "env": [{"name": k, "value": str(v)} for k, v in env.items()],
        })
    return out


class AntigravityProc(ClaudeProc):
    """Translate ACP notifications and RPC responses to Baude's Claude-shaped host events. What agy says with no
    session/prompt going (it wakes its model itself as a background command it ran ends, a turn already over) is a turn
    of its own (own_turn), over once agy's quiet for OWN_TURN_QUIET_S, so nothing shows it working after it's
    stopped (BaudeInternal#414)."""

    OWN_TURN_QUIET_S = 3

    def __init__(self, on_msg, on_exit, cwd, model, resume=None, env=None, exe=None, mode="default",
                 on_models=None, instructions=None, profile="", home=None, servers=None, allowed_tools=()):
        self.on_msg, self.on_exit = on_msg, on_exit
        self.dispatch = lambda fn: fn()
        self.cwd, self.model, self.mode = cwd, model, mode
        self.on_models = on_models
        self.instructions = instructions
        self.profile = profile
        self.servers = mcp_servers(servers)
        self.allowed_tools = set(allowed_tools or ())
        self.init_rid = "antigravity-initialize"
        self.req_ids = itertools.count(1)
        self.pending = {}
        self.asks = {}
        self.inputs = deque()
        self.lock = threading.RLock()
        self.thread = None
        self.turn = False
        self.own_turn = None  # (a turn agy started itself: its quiet timer, while it's going)
        self.prompts = set()  # (the turn's session/prompt requests not answered yet: its own and those steering it)
        self.turn_error = None
        self.turn_cancelled = False
        self.split = False  # (a steer sent: what agy says next is a message of its own, after it)
        self.stopping = False
        self.last_text = ""
        self.text_parts = []
        self.text_id = None
        self.thought_parts = []
        self.tools = {}
        self.context_usage = {}
        self.started_at = 0
        self.resume = resume
        self.config = []
        self.available_modes = []
        home = os.path.realpath(os.path.expanduser(home)) if home else resolve_home(profile)
        args, child_env = launch_spec(exe, home=home, env=env)
        self.subagents = Subagents(self, brain_dir(home))  # (agy's subagents, followed in its own records: #341)
        self.p = subprocess.Popen(args, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, text=True, bufsize=1, start_new_session=True,
                                  env=child_env)
        threading.Thread(target=self._read_acp, daemon=True).start()
        threading.Thread(target=self._read_errors, daemon=True).start()
        self.rpc("initialize", {"protocolVersion": 1,
                                "clientCapabilities": {"fs": {"readTextFile": False,
                                                                "writeTextFile": False}, "terminal": False},
                                "clientInfo": {"name": "baude", "title": "Baude", "version": "1"}},
                 self._initialized, self._failed)

    def emit(self, kind, **fields):
        self.dispatch(lambda: self.on_msg(self, {"type": kind, **fields}))

    def reply(self, rid, result=None, error=None):
        response = {"request_id": rid, "subtype": "error" if error else "success"}
        response["error" if error else "response"] = error if error else result or {}
        self.emit("control_response", response=response)

    def write(self, message):
        with self.lock:
            try:
                self.p.stdin.write(json.dumps({"jsonrpc": "2.0", **message}, ensure_ascii=False) + "\n")
                self.p.stdin.flush()
            except (BrokenPipeError, OSError, ValueError):
                pass

    def rpc(self, method, params, success, failure):
        rid = next(self.req_ids)
        with self.lock:
            self.pending[rid] = (success, failure)
        self.write({"id": rid, "method": method, "params": params})
        return rid

    def _read_acp(self):
        for line in self.p.stdout:
            try:
                message = json.loads(line)
            except ValueError:
                if line.strip():
                    self.emit("_stderr", text=line.strip())
                continue
            if not isinstance(message, dict):
                continue
            try:
                if "method" in message:
                    self.event(message)
                elif "id" in message:
                    with self.lock:
                        callback = self.pending.pop(message["id"], None)
                    if callback:
                        if "error" in message:
                            error = message["error"] if isinstance(message["error"], dict) else {}
                            callback[1](error.get("message") or "Antigravity request failed")
                        else:
                            callback[0](message.get("result") or {})
            except (KeyError, TypeError, ValueError) as exc:
                self._failed(f"Invalid Antigravity ACP response: {exc}")
                break
        code = self.p.wait()
        self.dispatch(lambda: self.on_exit(code))

    def _read_errors(self):
        for line in self.p.stderr:
            if line.strip():
                self.emit("_stderr", text=line.strip())

    def _failed(self, error):
        self._flush_thought()
        self.reply(self.init_rid, error=error)
        self.result(error)
        self.stopping = True
        self.kill()

    def _initialized(self, result):
        if result.get("protocolVersion") != 1:
            return self._failed("Antigravity does not support ACP v1")
        version = (result.get("agentInfo") or {}).get("version")
        if not supported_version(version):
            return self._failed(f"Antigravity {version} cannot serve Baude; update agy to 1.5.1 or later")
        caps = result.get("agentCapabilities") or {}
        params = {"cwd": self.cwd, "mcpServers": list(self.servers)}
        if self.instructions:
            if (caps.get("sessionCapabilities") or {}).get("systemPrompt") is not None:
                params["systemPrompt"] = {"mode": "append", "content": [{"type": "text", "text": self.instructions}]}
                self.instructions = None
            elif (((caps.get("_meta") or {}).get("antigravity") or {}).get("systemPrompt") or {}).get("append"):
                params["_meta"] = {"antigravity": {"systemPrompt": {"append": self.instructions}}}
                self.instructions = None
        if self.resume:
            fresh = dict(params)
            params["sessionId"] = self.resume
            if "resume" in (caps.get("sessionCapabilities") or {}):
                method = "session/resume"
            elif caps.get("loadSession"):
                method = "session/load"
            else:
                return self._failed("Antigravity cannot resume this session")

            def unknown(_error):  # (a session this agy has never seen or has dropped: a new one, the message still sent)
                self.resume = None
                self.rpc("session/new", fresh, self._opened, self._failed)
            return self.rpc(method, params, self._opened, unknown)
        self.rpc("session/new", params, self._opened, self._failed)

    def _opened(self, result):
        self.thread = result.get("sessionId") or self.resume
        if not self.thread:
            return self._failed("Antigravity did not return a session ID")
        self._set_config(result.get("configOptions") or [])
        modes = result.get("modes") or {}
        self.available_modes = modes.get("availableModes") or []
        if (why := self._unoffered(self.mode)) is not None:
            return self._failed(why)
        def ready():
            self.emit("system", subtype="init", session_id=self.thread, model=self.model)
            self.reply(self.init_rid, {"current_permission_mode": self.mode, "commands": [],
                                       "applied": {"model": self.model, "effort": None}})
            self.advance()
        native = ANTIGRAVITY_NATIVE[self.mode]
        if native != (modes.get("currentModeId") or "default"):  # (agy opens and resumes each session in Default)
            self.rpc("session/set_mode", {"sessionId": self.thread, "modeId": native},
                     lambda _result: self._select_model(ready), self._failed)
        else:
            self._select_model(ready)

    def _unoffered(self, mode):
        """Why this agy can't run in Baude's permission mode, or None when it can."""
        native = ANTIGRAVITY_NATIVE.get(mode)
        if native is None:
            return f"Unsupported Antigravity permission mode: {mode}"
        if native != "default" and not any(m.get("id") == native for m in self.available_modes):
            return f"This Antigravity runtime does not offer {native} mode"
        return None

    def _set_config(self, options):
        self.config = options
        choices = model_options(options)
        if choices and self.on_models:
            self.on_models(choices)

    def _select_model(self, done, failed=None):
        failed = failed or self._failed
        wanted = self.model.removeprefix("antigravity/")
        if wanted == "default":
            return done()
        choices = model_options(self.config)
        if choices and not any(c.get("resolvedModel") == wanted for c in choices):
            return failed(f"Antigravity model {wanted} is unavailable for this account")
        if self.config:
            self.rpc("session/set_config_option", {"sessionId": self.thread, "configId": "model", "value": wanted},
                     lambda result: (self._set_config(result.get("configOptions") or self.config), done()), failed)
        else:
            self.rpc("session/set_model", {"sessionId": self.thread, "modelId": wanted},
                     lambda _result: done(), failed)

    def advance(self):
        with self.lock:
            if not self.thread or self.turn or not self.inputs:
                return
            msg = self.inputs.popleft()
            self.turn = True
            self.last_text = ""
            self.text_parts = []
            self.text_id = None
            self.thought_parts = []
            self.tools = {}
            self.started_at = time.monotonic()
            self.turn_error = None
            self.turn_cancelled = False
        try:
            prompt = content_blocks((msg.get("message") or {}).get("content", ""))
        except ValueError as exc:
            self.finish(str(exc))
            return
        if self.instructions:
            prompt.insert(0, {"type": "text", "text": self.instructions})
            self.instructions = None
        self._prompt(prompt)

    def steer(self, msg):
        """A message sent while a turn's going given to it at once: agy takes a session/prompt that comes during its
        turn into that turn (its steer), as the next thing the model reads, the answer to a question it asked in
        the chat included. One agy refuses, or that can't be sent it, is kept for a turn of its own, as before (lock
        held)."""
        try:
            prompt = content_blocks((msg.get("message") or {}).get("content", ""))
        except ValueError:
            self.inputs.append(msg)  # (its turn says why, once this one's over)
            return
        self.split = True
        self._prompt(prompt, refused=msg)

    def _prompt(self, prompt, refused=None):
        """(a turn going) prompt sent as a session/prompt of the turn's; refused: the message to keep for a turn of
        its own if agy won't take it (a steer), else the turn's own, whose failure is the turn's."""
        rid = []

        def done(result):
            reason = result.get("stopReason")
            self._prompt_over(rid[0], None if reason in ("end_turn", "cancelled") else reason, reason == "cancelled")

        def failed(error):
            if refused is not None:
                with self.lock:
                    self.inputs.append(refused)
                self._prompt_over(rid[0], None, False)
            else:
                self._prompt_over(rid[0], error, False)

        with self.lock:  # (held till the id's kept: its answer, on the reader thread, waits for it)
            rid.append(self.rpc("session/prompt", {"sessionId": self.thread, "prompt": prompt}, done, failed))
            self.prompts.add(rid[0])

    def _prompt_over(self, rid, error, cancelled):
        """One of the turn's session/prompt requests answered; the turn's over once all of them are (a steer agy took
        after the turn it came at had ended is a turn of its own, run on in the same one)."""
        with self.lock:
            self.prompts.discard(rid)
            self.turn_error = self.turn_error or error
            self.turn_cancelled = self.turn_cancelled or cancelled
            if self.prompts or not self.turn:
                return
            error, interrupted = self.turn_error, self.turn_cancelled and not self.turn_error
        self.finish(error, interrupted=interrupted)

    def result(self, error=None, interrupted=False):
        self.emit("result", subtype="error_during_execution" if interrupted else "error" if error else "success",
                  result=error or self.last_text, is_error=bool(error), num_turns=1,
                  duration_ms=int((time.monotonic() - self.started_at) * 1000) if self.started_at else 0,
                  usage={})

    def _said_unprompted(self, kind, update):
        """agy said something: with no turn going, one of its own begun (a call's end alone isn't: its result's the
        last turn's); with one of its own going, its quiet timer started again."""
        with self.lock:
            if self.turn and self.own_turn is None:
                return
            if not self.turn:
                if kind in ("tool_call", "tool_call_update") and update.get("toolCallId") in self.tools:
                    return
                self.turn = True
                self.last_text, self.text_parts, self.text_id, self.thought_parts = "", [], None, []
                self.started_at, self.turn_error, self.turn_cancelled = time.monotonic(), None, False
            else:
                self.own_turn.cancel()
            self.own_turn = threading.Timer(self.OWN_TURN_QUIET_S, self._own_turn_quiet)
            self.own_turn.daemon = True
            self.own_turn.start()

    def _own_turn_quiet(self, interrupted=False):
        """agy quiet since its own turn last said anything (or it's interrupted): that turn over."""
        with self.lock:
            if self.own_turn is None:
                return
            self.own_turn.cancel()
            self.own_turn = None
        self.finish(interrupted=interrupted)

    def finish(self, error=None, interrupted=False):
        self._flush_thought()
        self._flush_text()
        if not error and not interrupted and (reset := quota_reset(self.last_text)) is not None:
            error = self.quota_used_up(reset)  # (its quota notice: the turn a usage limit's stopped, as Claude's
            # and Codex's are, BaudeInternal#346)
        with self.lock:
            self.turn = False
            self.asks.clear()
        self.result(error, interrupted)
        self.advance()

    def quota_used_up(self, reset):
        """agy said its subscription's quota is used up, till reset: the turn's error, its notice, as a usage limit's
        (limit_reset: its chat resumed once it resets, where its subscription's Auto Resume on Reset is on); the
        subscription disabled by itself, where its Auto Disable on Exhaustion is (its host's chats on it stopped)."""
        import sqlite3
        from baudelib import hostresume
        self.limit_reset = reset
        key = accounts.usage_key("antigravity", self.profile)
        try:
            # Auto-disable the whole Antigravity subscription only when limits confirm every other model family is
            # also exhausted (never blindly disable when usage hasn't been read, so child bots on other families keep
            # running).
            read = accounts.last_usage().get(key)
            all_spent = accounts.all_families_exhausted(read[1] if read else None, "antigravity", self.model)
            if all_spent and accounts.exhausted(key, hostresume.after(reset)) and self.on_disabled is not None:
                self.on_disabled(key, reset)
        except (OSError, sqlite3.Error):
            pass
        return self.last_text.strip()

    def _text(self, update, thinking=False):
        block = update.get("content") or {}
        if block.get("type") != "text" or not block.get("text"):
            return
        text = block["text"]
        if self.split:  # (the message sent at the turn comes before what agy says after it)
            self.split = False
            self._flush_thought()
            self._flush_text()
        if thinking:
            self._flush_text()
            self.thought_parts.append(text)
            return
        self._flush_thought()
        if not self.text_parts:
            self.text_id = str(uuid.uuid4())
            self.emit("stream_event", event={"type": "message_start", "message": {"id": self.text_id}})
            self.emit("stream_event", event={"type": "content_block_start", "index": 0,
                                               "content_block": {"type": "text"}})
        self.text_parts.append(text)
        self.last_text += text
        self.emit("stream_event", event={"type": "content_block_delta", "index": 0,
                                           "delta": {"type": "text_delta", "text": text}})

    def _flush_thought(self):
        if self.thought_parts:
            self.emit("assistant", message={"id": str(uuid.uuid4()), "role": "assistant", "model": self.model,
                "content": [{"type": "thinking", "thinking": "".join(self.thought_parts)}]})
            self.thought_parts = []

    def _flush_text(self):
        if self.text_parts:
            self.emit("assistant", message={"id": self.text_id, "role": "assistant", "model": self.model,
                "content": [{"type": "text", "text": "".join(self.text_parts)}]})
            self.text_parts = []
            self.text_id = None

    def _tool(self, update):
        tool_id = update.get("toolCallId")
        if not tool_id:
            return
        if tool_id not in self.tools:
            self._flush_thought()
            self._flush_text()
            name, inp = normalize_tool(update)
            self.tools[tool_id] = name
            self.emit("assistant", message={"id": tool_id, "role": "assistant", "content": [
                {"type": "tool_use", "id": tool_id, "name": name, "input": inp}]})
            if name == "Agent":
                self.subagents.started(tool_id, inp)
        if update.get("status") in ("completed", "failed"):
            output = _tool_output(update)
            if len(output) > 32_000:
                output = "[Earlier output truncated]\n" + output[-32_000:]
            self.emit("user", message={"role": "user", "content": [{"type": "tool_result",
                "tool_use_id": tool_id, "content": output, "is_error": update["status"] == "failed"}]})
            self.tools.pop(tool_id, None)

    def _auto_allowed(self, tool):
        if not self.allowed_tools:
            return False
        title = (tool.get("title") or "").strip()
        if title in self.allowed_tools:
            return True
        name, _inp = normalize_tool(tool)
        return name in self.allowed_tools

    def event(self, message):
        method, params = message.get("method"), message.get("params") or {}
        if method == "session/update":
            if params.get("sessionId") != self.thread:
                return
            update = params.get("update") or {}
            kind = update.get("sessionUpdate")
            if kind in ("agent_message_chunk", "agent_thought_chunk", "tool_call", "tool_call_update"):
                self._said_unprompted(kind, update)
            if kind == "agent_message_chunk":
                self._text(update)
            elif kind == "agent_thought_chunk":
                self._text(update, thinking=True)
            elif kind in ("tool_call", "tool_call_update"):
                self._tool(update)
            elif kind == "config_option_update":
                self._set_config(update.get("configOptions") or [])
            elif kind == "usage_update":
                self.context_usage = {"totalTokens": update.get("used"), "maxTokens": update.get("size"),
                                      "showWithoutLimit": True}
                self.emit("system", subtype="codex_context", usage=self.context_usage)
                cost = update.get("cost") if isinstance(update.get("cost"), dict) else {}
                try:
                    accounts.note_antigravity_usage(self.profile, self.thread, update.get("used"),
                                                    update.get("size"), cost.get("amount"), cost.get("currency"))
                except OSError as exc:
                    self.emit("_stderr", text=f"Antigravity usage could not be saved: {exc}")
        elif method == "session/request_permission" and "id" in message:
            rid = message["id"]
            tool = params.get("toolCall") or {}
            options = params.get("options") or []
            if self.mode == "bypassPermissions" or self._auto_allowed(tool):
                choice = next((o for o in options if o.get("kind") == "allow_once"), None) or \
                    next((o for o in options if o.get("kind") == "allow_always"), None)
                if choice:
                    self.write({"id": rid, "result": {"outcome": {"outcome": "selected",
                                                               "optionId": choice["optionId"]}}})
                    return
            self.asks[rid] = options
            name, inp = normalize_tool(tool)
            self.emit("control_request", request_id=rid, request={"subtype": "can_use_tool",
                      "tool_name": name, "input": inp, "tool_use_id": tool.get("toolCallId")})
        elif "id" in message:
            self.write({"id": message["id"], "error": {"code": -32601, "message": "Method not supported"}})

    def send(self, msg):
        kind = msg.get("type")
        if kind == "user":
            with self.lock:  # (the turn's prompts checked and the steer sent at once: it can't end in between)
                if self.turn and self.prompts:
                    return self.steer(msg)
                self.inputs.append(msg)
            self.advance()
        elif kind == "control_response":
            answer = msg.get("response") or {}
            rid = answer.get("request_id")
            options = self.asks.pop(rid, [])
            allowed = (answer.get("response") or {}).get("behavior") == "allow"
            choice = next((o for o in options if o.get("kind") in
                           (("allow_once", "allow_always") if allowed else ("reject_once", "reject_always"))), None)
            outcome = {"outcome": "selected", "optionId": choice["optionId"]} if choice else {"outcome": "cancelled"}
            self.write({"id": rid, "result": {"outcome": outcome}})
        elif kind == "control_request":
            self.request(msg.get("request_id"), msg.get("request") or {})

    def request(self, rid, request):
        subtype = request.get("subtype")
        if subtype == "interrupt":
            if self.own_turn is not None:  # (agy's own: no prompt to cancel, so over now)
                self.write({"method": "session/cancel", "params": {"sessionId": self.thread}})
                self.reply(rid, {"running": True})
                return self._own_turn_quiet(interrupted=True)
            if self.turn:
                with self.lock:
                    open_asks, self.asks = list(self.asks), {}
                for ask in open_asks:
                    self.write({"id": ask, "result": {"outcome": {"outcome": "cancelled"}}})
                self.write({"method": "session/cancel", "params": {"sessionId": self.thread}})
            self.reply(rid, {"running": self.turn})
        elif subtype == "get_context_usage":
            self.reply(rid, self.context_usage)
        elif subtype == "get_settings":
            self.reply(rid, {"applied": {"model": self.model, "effort": None}})
        elif subtype == "set_model" and str(request.get("model", "")).startswith("antigravity/"):
            self.model = request["model"]
            self._select_model(lambda: self.reply(rid), lambda error: self.reply(rid, error=error))
        elif subtype == "set_permission_mode":
            wanted = request.get("mode") or "default"
            if self._unoffered(wanted) is not None:
                return self.reply(rid, error="Antigravity does not support that permission mode")
            self.rpc("session/set_mode", {"sessionId": self.thread, "modeId": ANTIGRAVITY_NATIVE[wanted]},
                     lambda _result: (setattr(self, "mode", wanted), self.reply(rid)),
                     lambda error: self.reply(rid, error=error))
        elif subtype == "apply_flag_settings":
            self.reply(rid)
        else:
            self.reply(rid, error=f"Antigravity backend does not support {subtype}")

    def kill(self):
        self.stopping = True
        if self.own_turn is not None:
            self.own_turn.cancel()
        self.subagents.stop()
        super().kill()  # (asked to end, its group with it, and made to: ClaudeProc's)


def probe(exe, cwd, profile="", timeout=90, home=None):
    """Ask a disposable ACP session whether this account is signed in and what models it offers."""
    import tempfile
    with tempfile.TemporaryDirectory(prefix="baude-antigravity-") as folder:
        result, authed = [], [False]
        ready = threading.Event()

        def received(_proc, msg):
            if msg.get("type") == "control_response":
                if (msg.get("response") or {}).get("subtype") == "success":
                    authed[0] = True
                ready.set()

        proc = AntigravityProc(received, lambda _code: ready.set(), folder, "antigravity/default", exe=exe,
                               on_models=lambda choices: result.extend(choices), profile=profile, home=home)
        try:
            ready.wait(timeout)
            return authed[0], result
        finally:
            proc.kill()


def probe_home(exe, home, timeout=45):
    """Check whether an isolated Gemini directory is signed in under its own file-backed storage."""
    return probe(exe, home, profile="", timeout=timeout, home=home)


def discover(exe, cwd, profile=""):
    """Ask a disposable ACP session for this account's available models."""
    return probe(exe, cwd, profile)[1]
