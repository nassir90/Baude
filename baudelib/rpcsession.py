"""A JSON-RPC agent over stdio (Codex's App Server, Antigravity's ACP) as a Baude host process: its requests and their
answers, what it says routed to its event handler, and Claude Code's control protocol answered in its terms. Each
provider keeps its own framing (WIRE), turns (advance, finish) and events, and says: steered(msg) (lock held), whether
a message sent now is given to the turn going on; decide(rid, allow), a permission it asked for answered; answer(rid,
subtype, request), a control request of its own answered (True) or not one it takes (False)."""
import itertools
import json
import subprocess
import threading
from collections import deque

from baudelib.claude import ClaudeProc


class RpcSession(ClaudeProc):
    NAME = "JSON-RPC"  # (the provider, as its errors name it)
    WIRE = {}  # (what every message it's sent carries: ACP's jsonrpc)
    effort = None

    def __init__(self, args, cwd, env):
        self.lock = threading.RLock()
        self.ids, self.pending = itertools.count(1), {}  # (request id -> (done(result), failed(error)))
        self.req_ids = itertools.count(1)  # (ClaudeProc.control's ids)
        self.error_code = None  # (the code of the last error a request was answered with)
        self.asks, self.inputs = {}, deque()
        self.context_usage, self.last_text = {}, ""
        self.p = subprocess.Popen(args, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  text=True, bufsize=1, env=env, start_new_session=True)  # (a group of its own: what
        # it runs, killed with it, kill_hard)
        threading.Thread(target=self.read_stdout, daemon=True).start()
        threading.Thread(target=self.read_stderr, daemon=True).start()

    def write(self, message):
        with self.lock:
            try:
                self.p.stdin.write(json.dumps({**self.WIRE, **message}) + "\n")
                self.p.stdin.flush()
            except (OSError, ValueError):
                self.close_stdin()

    def rpc(self, method, params, done, failed):
        with self.lock:
            rid = next(self.ids)
            self.pending[rid] = done, failed
            self.write({"id": rid, "method": method, "params": params})
        return rid

    def read_stdout(self):
        try:
            for line in self.p.stdout:
                try:
                    msg = json.loads(line)
                except ValueError:
                    self.notice(line)
                    continue
                if not isinstance(msg, dict):
                    continue
                method, rid = msg.get("method"), msg.get("id")
                try:
                    if method:
                        self.event(method, rid, msg.get("params") or {})
                        continue
                    with self.lock:
                        callbacks = self.pending.pop(rid, None)
                    if callbacks is None:
                        continue
                    done, failed = callbacks
                    if "error" in msg:
                        error = msg["error"] if isinstance(msg["error"], dict) else {}
                        self.error_code = error.get("code")  # (what the failed callback may ask about)
                        failed(error.get("message") or f"{self.NAME} request failed")
                    else:
                        done(msg.get("result") or {})
                except (KeyError, TypeError, ValueError) as exc:
                    self.fail(f"Invalid {self.NAME} response: {exc}")
                    break
        finally:
            self.close_stdin()
            code = self.p.wait()
            self.dispatch(lambda: self.on_exit(code))

    def read_stderr(self):
        for line in self.p.stderr:
            self.notice(line)

    def notice(self, line):
        """A line it wrote that isn't a message: its stderr's, or stdout's that isn't JSON."""
        if line.strip():
            self.emit("_stderr", text=line.strip())

    def event(self, method, rid, params):
        if rid is not None:
            self.reject(rid, f"Unsupported {self.NAME} request: {method}")

    def reject(self, rid, message):
        self.write({"id": rid, "error": {"code": -32601, "message": message}})

    def emit(self, kind, **fields):
        self.dispatch(lambda: self.on_msg(self, {"type": kind, **fields}))

    def reply(self, rid, result=None, error=None):
        fields = {"subtype": "error", "error": error} if error else {"subtype": "success", "response": result or {}}
        self.emit("control_response", response={"request_id": rid, **fields})

    def result(self, error=None, interrupted=False, duration=0, usage=None):
        # (a turn stopped ends as Claude Code's does: error_during_execution, Baude's chat says it stopped, not failed)
        self.emit("result", subtype="error_during_execution" if interrupted else "error" if error else "success",
                  result=error or self.last_text, is_error=bool(error), duration_ms=duration, num_turns=1,
                  usage=usage or {})

    def fail(self, error):
        """It can't go on: its start refused, the turn ended with why, and it's stopped."""
        self.stopping = True
        self.reply(self.init_rid, error=error)
        self.result(error)
        self.kill()

    def send(self, msg):
        kind = msg.get("type")
        if kind == "user":
            with self.lock:
                if self.steered(msg):
                    return
                self.inputs.append(msg)
            self.advance()
        elif kind == "control_response":
            answer = msg.get("response") or {}
            self.decide(answer.get("request_id"), (answer.get("response") or {}).get("behavior") == "allow")
        elif kind == "control_request":
            self.request(msg.get("request_id"), msg.get("request") or {})

    def request(self, rid, request):
        subtype = request.get("subtype")
        if subtype == "get_context_usage":
            self.reply(rid, self.context_usage)
        elif subtype == "get_settings":
            self.reply(rid, {"applied": {"model": self.model, "effort": self.effort}})
        elif not self.answer(rid, subtype, request):
            self.reply(rid, error=f"{self.NAME} backend does not support {subtype}")
