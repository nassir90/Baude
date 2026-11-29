"""A chat whose agent says something after its turn's over, with nothing to end the turn that starts (agy waking its
model as a background command ends, the turn cut short by its quota notice: BaudeInternal#414), is listed working; an
interrupt its agent answers with no turn going ends it on the host too, so no head goes on showing it working (the
desktop says "wasn't running: turn ended" of it)."""
import json
import os
import shlex
import sys
import tempfile
import threading
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
TMP = os.path.realpath(tempfile.mkdtemp(prefix="baude-dots-"))
for var, sub in (("HOME", "home"), ("XDG_DATA_HOME", "xdg-data"), ("XDG_CONFIG_HOME", "xdg-config"),
                 ("XDG_CACHE_HOME", "xdg-cache"), ("XDG_STATE_HOME", "xdg-state"), ("CLAUDE_CONFIG_DIR", "claude")):
    os.environ[var] = os.path.join(TMP, sub)
    os.makedirs(os.environ[var], exist_ok=True)
os.environ["BAUDE_RUNTIME_DIR"] = tempfile.mkdtemp(prefix="bdd-", dir="/tmp")
os.environ.update(BAUDE_SSH="false", BAUDE_MENU_BAR="0", BAUDE_UPDATE="0", BAUDE_GH="")
AGENT = '''import json, sys, threading, time
def send(obj):
    print(json.dumps(obj), flush=True)
for line in sys.stdin:
    msg = json.loads(line)
    request = msg.get("request") or {}
    if request.get("subtype") == "initialize":
        send({"type": "control_response", "response": {"subtype": "success", "request_id": msg["request_id"],
              "response": {"commands": [], "models": []}}})
    elif request.get("subtype") == "interrupt":  # (no turn of its own going: as agy's adapter says it)
        send({"type": "control_response", "response": {"subtype": "success", "request_id": msg["request_id"],
              "response": {"running": False}}})
    elif msg.get("type") == "user":
        send({"type": "result", "subtype": "error", "is_error": True, "result": "quota reached", "num_turns": 1})
        time.sleep(0.3)  # (then it says something more, with no turn going: its turn's never ended)
        send({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "late"}}})
'''
FAKE = os.path.join(TMP, "agent")
with open(FAKE, "w") as f:
    f.write(f"#!/bin/sh\nexec {shlex.quote(sys.executable)} -c {shlex.quote(AGENT)} \"$@\"\n")
os.chmod(FAKE, 0o755)
os.environ["BAUDE_CLAUDE"] = FAKE

from baudelib import wire  # noqa: E402
from baudelib.server import Server  # noqa: E402


def wait(cond, what, timeout=10):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if (got := cond()):
            return got
        time.sleep(0.05)
    raise AssertionError(f"timed out waiting for {what}")


class DeadDots(unittest.TestCase):
    def test_interrupt_with_no_turn_lists_it_idle(self):
        host = Server(state_dir=os.path.join(TMP, "state"), name="Studio", log=lambda _t: None,
                      socket_path=os.path.join(os.environ["BAUDE_RUNTIME_DIR"], "h.sock"))
        threading.Thread(target=host.serve_forever, daemon=True).start()
        self.addCleanup(host.stopped.set)
        ch, _ = wire.connect_local(host.socket_path)
        got, replies = [], {}

        def read():
            for m in ch:
                (replies.__setitem__(m["req"], m) if m.get("req") is not None else got.append(m))
        folder = os.path.join(TMP, "work")
        os.makedirs(folder, exist_ok=True)
        ch.send({"op": "start", "prompt": "", "cwd": folder, "draft": True, "req": 1})
        threading.Thread(target=read, daemon=True).start()
        sid = wait(lambda: replies.get(1), "the start")["session"]["id"]
        ch.send({"op": "attach", "session": sid, "live": True, "req": 2})
        wait(lambda: replies.get(2), "the attach")

        def state():
            with host.lock:
                return host.sessions[sid].state()
        ch.send({"op": "input", "session": sid, "msg": {"type": "user", "message": {"role": "user", "content": "hi"}}})
        wait(lambda: any(m.get("msg", {}).get("type") == "result" for m in got), "its turn's end")
        wait(lambda: any(m.get("msg", {}).get("type") == "stream_event" for m in got), "what it said after")
        self.assertEqual(state(), "working", "a turn it started itself, never ended: listed working")
        ch.send({"op": "input", "session": sid, "msg": {"type": "control_request", "request_id": "stop-1",
                                                        "request": {"subtype": "interrupt"}}})
        answer = wait(lambda: next((m for m in got if (m.get("msg", {}).get("response") or {}).get("request_id")
                                    == "stop-1"), None), "the interrupt's answer")
        self.assertIs(answer["msg"]["response"]["response"]["running"], False)
        wait(lambda: state() == "idle", "listed idle once its agent says it isn't at a turn")


if __name__ == "__main__":
    unittest.main()
