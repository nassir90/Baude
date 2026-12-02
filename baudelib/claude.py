"""Claude Code's process: the claude binary found, and run headless (`claude -p`) speaking the stream-json protocol on
stdin and stdout, the one the Agent SDK speaks. No GTK: Baude delivers what it says on its main loop (its ClaudeProc's
dispatch), the headless server (baudelib.server) on its own threads."""
import glob
import itertools
import json
import os
import re
import shutil
import signal
import sqlite3
import subprocess
import sys
import threading

from baudelib import accounts, hostresume, wording

# what a claude started from inside another one inherits (from a Claude Desktop or terminal session) and must not:
# claude_env leaves it out (fixes.py's claude runs too)
HOST_SESSION_ENV = ("CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_HOST_SESSION_ID",
                    "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN",
                    "CLAUDE_PID", "CLAUDE_CODE_DESKTOP_APP_VERSION", "CLAUDE_CODE_SESSION_ATTENDED",
                    # (the host's login: with these a claude asks the program that started it to refresh its token,
                    # which Baude never does, and takes the host's account for its own)
                    "CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH", "CLAUDE_CODE_HOST_AUTH_REFRESH_TIMEOUT_MS",
                    "CLAUDE_CODE_SDK_HAS_OAUTH_REFRESH", "CLAUDE_CODE_SDK_HAS_SESSIONS_OAUTH_REFRESH",
                    "CLAUDE_CODE_OAUTH_SCOPES", "CLAUDE_CODE_ACCOUNT_UUID", "CLAUDE_CODE_ORGANIZATION_UUID",
                    "CLAUDE_CODE_USER_EMAIL",
                    # (the host session's own: its claude, a versioned build's path; its effort; and --bare, under
                    # which a claude reads no login of its own, OAuth's or the keychain's)
                    "CLAUDE_CODE_EXECPATH", "CLAUDE_EFFORT", "CLAUDE_CODE_SIMPLE")


# (value, label). MODELS is only a fallback: the CLI's initialize response lists the real
# models, and reports the permission mode it actually started in.
MODELS = [("opus", "Opus"), ("fable", "Fable"), ("sonnet", "Sonnet"), ("haiku", "Haiku")]


MODES = [("default", wording.say("mode_effort.manual")), ("acceptEdits", wording.say("mode_effort.accept_edits")),
         ("plan", wording.say("mode_effort.plan")), ("auto", wording.say("mode_effort.auto")),
         ("dontAsk", wording.say("mode_effort.dont_ask")), ("bypassPermissions", wording.say("mode_effort.bypass"))]


EFFORT_LABELS = {"off": wording.say("mode_effort.effort_off"), "low": wording.say("mode_effort.effort_low"),
                 "medium": wording.say("mode_effort.effort_medium"), "high": wording.say("mode_effort.effort_high"),
                 "xhigh": wording.say("mode_effort.effort_xhigh"), "max": wording.say("mode_effort.effort_max")}


MACOS_DESKTOP_CLAUDE = "~/Library/Application Support/Claude/claude-code"


_FLAGS = {}  # (exe, its size and time) -> the flags looked for in it: has_flag


def has_flag(exe, flag):
    """Does this claude know flag (an option of a newer one: --chrome)? Its file is searched for it, never run, once
    per version: a claude too old for it would refuse to start with it."""
    import mmap
    path = shutil.which(exe) or exe
    try:
        path = os.path.realpath(path)
        st = os.stat(path)
        key = (path, st.st_size, st.st_mtime_ns)
        if (flag, key) not in _FLAGS:
            with open(path, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
                _FLAGS[(flag, key)] = m.find(flag.encode()) >= 0
        return _FLAGS[(flag, key)]
    except (OSError, ValueError):
        return False


_PASSED_OVER = set()  # ((var, its value): a claude named that isn't there, said once: claude_exe)


def claude_exe(var="BAUDE_CLAUDE"):
    """The claude binary: var's (BAUDE_CLAUDE; Record's RECORD_CLAUDE), else claude on PATH, else (macOS) the newest
    one the Claude desktop app keeps (claude-code/<version>/<build>/claude.app), as the desktop app puts none on PATH.
    Looked for again each time: a var naming one that's gone (an old desktop build, removed as the app updated) is
    passed over, not run."""
    exe = os.environ.get(var)
    if exe and shutil.which(exe):
        return exe
    if exe and (var, exe) not in _PASSED_OVER:  # (said once, on stderr: the host process's in its host.log)
        _PASSED_OVER.add((var, exe))
        print(f"{var}={exe} isn't there to run: using the claude found without it", file=sys.stderr, flush=True)
    exe = shutil.which("claude")  # (~/.local/bin, where its installer puts it, on PATH: baudelib.BIN_FOLDERS)
    if exe:
        return exe
    return (desktop_claude() if sys.platform == "darwin" else None) or "claude"


def desktop_claude():
    """(macOS) The newest claude the Claude desktop app keeps, or None."""
    root = os.path.expanduser(MACOS_DESKTOP_CLAUDE)
    found = []
    for path in glob.glob(os.path.join(root, "*", "*", "claude.app", "Contents", "MacOS", "claude")):
        version = os.path.relpath(path, root).split(os.sep)[0]
        if os.access(path, os.X_OK) and re.fullmatch(r"\d+(\.\d+)*", version):
            found.append((tuple(int(n) for n in version.split(".")), os.path.getmtime(path), path))
    return max(found)[2] if found else None


_CLAUDE_VERSION = {}  # (a claude's resolved path: its version, asked once)


def claude_path():
    """The claude binary claude_exe gives, its links followed: what claude_version's are kept by."""
    exe = claude_exe()
    return os.path.realpath(shutil.which(exe) or exe)


def claude_version():
    """The Claude Code's version (2.1.300) that claude_exe gives now, or None: another build's, once it's switched to."""
    path = claude_path()
    if path not in _CLAUDE_VERSION:
        try:
            out = subprocess.run([path, "--version"], capture_output=True, text=True, timeout=15,
                                 stdin=subprocess.DEVNULL).stdout
        except (OSError, subprocess.TimeoutExpired):
            out = ""
        m = re.search(r"\b(\d+)\.(\d+)\.(\d+)\b", out)
        _CLAUDE_VERSION[path] = m.group(0) if m else None
    return _CLAUDE_VERSION[path]


# what a claude started from inside another one inherits (baude run from a Claude Desktop or terminal
# session): it would label its transcript as that host's ("Claude Desktop"), claim its session id and
# talk to its messaging socket. baude's claude is its own session.
def claude_env():
    return {k: v for k, v in os.environ.items() if k not in HOST_SESSION_ENV}


def spent_since(proc, msg):
    """What a result adds to what's been spent. Its total_cost_usd is the session's so far, not the turn's: every turn's
    again, added up, came to six times what was spent in seven turns. On --resume claude counts on from the session's
    last cost-state (written as it exits; not if it's killed), so proc.cost_seen starts there (h_result) and is the
    last total it gave; one lower than that is a count started again."""
    spent = float(msg.get("total_cost_usd") or 0)
    seen = getattr(proc, "cost_seen", 0.0)
    if proc is not None:
        proc.cost_seen = spent
    return spent - seen if spent >= seen else spent


class ClaudeProc:
    """Owns the claude subprocess. Callbacks are delivered through dispatch (a callable that runs what it's given): as
    they're read, on the reading threads, unless a subclass says otherwise (Baude's, on the GTK main loop)."""

    dispatch = staticmethod(lambda fn: fn())
    env_of = None  # (a subclass's own environment for claude, in place of claude_env's: Record's, its child_env)
    limits_folder = None  # (where its rate_limit_events are kept: its host's state folder; None, this machine's)
    on_disabled = None  # (its subscription auto-disabled as a turn said it's exhausted: its host's, on_disabled(key, reset))
    limit_reset = None  # (when the usage limit that refused its turn resets, as it said: its host's, hostresume)

    def __init__(self, on_msg, on_exit, cwd, model, mode, resume=None, effort=None, extra=(), env=None, exe=None, profile=None):
        self.on_msg, self.on_exit = on_msg, on_exit
        self.req_ids = itertools.count(1)
        self.asks = {}  # request id -> a permission it asked for and hasn't been answered (BaudeWindow.detach_proc)
        exe = exe or claude_exe()  # (apple-claude for Apple's model: start_proc)
        args = [exe, "-p", "--input-format", "stream-json", "--output-format", "stream-json",
                "--verbose", "--include-partial-messages", "--permission-prompt-tool", "stdio",
                "--forward-subagent-text"]  # subagents' own messages, for the side panel
        if mode:  # the flag spells the protocol's "default" mode as "manual"
            args += ["--permission-mode", "manual" if mode == "default" else mode]
        if model:
            args += ["--model", model]
        if resume:
            args += ["--resume", resume]
        if effort:
            args += ["--effort", effort]
        args += list(extra)
        from baudelib import models
        child_env = (self.env_of() if self.env_of is not None else claude_env()) | (env or {})
        self.profile = ""
        self.remember_profile = False
        self.says_limits = models.model_program(model) == "claude"  # (its rate_limit_events: its account's usage)
        if models.model_program(model) == "claude":
            self.profile = accounts.claude_session_profile(resume) if profile is None else profile
            self.remember_profile = bool(self.profile and "--no-session-persistence" not in args)
        child_env, token_fd = accounts.claude_launch(child_env, self.profile)
        try:
            self.p = subprocess.Popen(args, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE, text=True, bufsize=1, start_new_session=True,  # (a
                                      # group of its own: what it runs, killed with it, kill_hard)
                                      env=child_env, pass_fds=() if token_fd is None else (token_fd,))
        finally:
            if token_fd is not None:  # (the child's copy is its own: the token read from it once, as it starts)
                os.close(token_fd)
        threading.Thread(target=self._read, args=(self.p.stdout, False), daemon=True).start()
        threading.Thread(target=self._read, args=(self.p.stderr, True), daemon=True).start()
        self.init_rid = self.control({"subtype": "initialize", "hooks": None, "perTaskStopAffordance": True})
        # (perTaskStopAffordance: every app has a stop of its own for each background task, stop_task, so claude's
        # interrupt stops only the turn and its background subagents go on; not said, it kills them with the turn)

    def _read(self, stream, is_err):
        for line in stream:
            line = line.strip()
            if not line:
                continue
            if is_err:
                self.dispatch(lambda m={"type": "_stderr", "text": line}: self.on_msg(self, m))
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                msg = {"type": "_stderr", "text": line}
            if not isinstance(msg, dict):  # (JSON that's no message: said as stderr is, not the reader's end)
                msg = {"type": "_stderr", "text": line}
            if self.remember_profile and msg.get("type") == "system" and msg.get("subtype") == "init" and msg.get("session_id"):
                accounts.remember_claude_session(msg["session_id"], self.profile)
                self.remember_profile = False
            if self.says_limits and (reset := hostresume.claude_limit(msg)) is not None:
                self.limit_reset = reset  # (a usage limit refused its turn: till when, for hostresume)
            if self.says_limits and msg.get("type") == "rate_limit_event":
                from baudelib.serverstate import state_home
                key = accounts.usage_key("claude", self.profile)
                try:
                    reset = self.limit_reset
                    if accounts.note_limits(self.limits_folder or state_home(), key, msg.get("rate_limit_info")) and \
                            accounts.exhausted(key, hostresume.after(reset) if reset is not None else None) and \
                            self.on_disabled is not None:
                        self.on_disabled(key, reset)  # (auto-disabled: its host's chats on it stopped)
                except (OSError, sqlite3.Error):
                    pass
            # (its handler looked up as it's delivered, not as it's read: a chat left mid-turn, or opened again, in between
            # gets what's after from its new one, BaudeWindow.detach_proc and attach_proc)
            self.dispatch(lambda m=msg: self.on_msg(self, m))
        if not is_err:
            code = self.p.wait()
            self.close_stdin()
            self.dispatch(lambda: self.on_exit(code))

    def send(self, obj):
        try:
            self.p.stdin.write(json.dumps(obj) + "\n")
            self.p.stdin.flush()
        except (BrokenPipeError, ValueError):
            self.close_stdin()

    def close_stdin(self):
        """Close our end of the pipe now: left to the garbage collector, unsent data would be
        flushed into a dead process and print a BrokenPipeError traceback."""
        try:
            self.p.stdin.close()
        except (BrokenPipeError, OSError, ValueError):
            pass  # close() still closes the file when its final flush fails

    def user(self, content, uuid=None, done=None):
        """content: a string, or a list of content blocks (text / image / document). uuid: the message's, as claude
        keeps it (what a revert names: rewind_conversation's target), else claude's own. done(answer): called once it's
        taken (op accepted) or refused (op error, why), on the main loop."""
        msg = {"type": "user", "message": {"role": "user", "content": content},
               "parent_tool_use_id": None, "session_id": ""} | ({"uuid": uuid} if uuid else {})
        if done is None:
            self.send(msg)
        else:
            self.send_taken(msg, done)

    def send_taken(self, obj, done):
        """obj sent, and done told it's taken: a claude of this process takes it as it's written."""
        self.send(obj)
        done({"op": "accepted"})

    def control(self, request):
        rid = f"baude_{next(self.req_ids)}"
        self.send({"type": "control_request", "request_id": rid, "request": request})
        return rid

    def respond(self, request_id, response):
        self.send({"type": "control_response",
                   "response": {"subtype": "success", "request_id": request_id, "response": response}})

    KILL_WAIT = 10  # s for a claude told to end (SIGTERM) to go, before it's killed outright, as docker stop and
    # systemd give a process (BaudeInternal#474): long enough to write what it has; one stuck won't

    def kill(self):
        """Told to end (SIGTERM, terminate), and killed outright (kill_hard) if it's still there KILL_WAIT later."""
        if self.p.poll() is None:
            self.terminate()
            timer = threading.Timer(self.KILL_WAIT, self.kill_hard)
            timer.daemon = True
            timer.start()
        self.close_stdin()

    def _signal(self, sig):
        """sig to it and what it runs (a command, its MCP servers) if it leads a group of its own, as it's started in
        one; else to it alone. Nothing if it's gone."""
        if self.p.poll() is not None:
            return
        try:
            if os.getpgid(self.p.pid) == self.p.pid:
                return os.killpg(self.p.pid, sig)
        except OSError:
            pass
        try:
            self.p.send_signal(sig)
        except OSError:
            pass

    def terminate(self):
        """Asked to end (SIGTERM): what it has written, and it goes."""
        self._signal(signal.SIGTERM)

    def kill_hard(self):
        """One told to end that hasn't (kill): killed outright (SIGKILL), with what it runs."""
        self._signal(signal.SIGKILL)
