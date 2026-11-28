"""A chat's permission asks, answered as it says once nobody's there to (serversessions.ask_timer)."""
import os
import sys
import threading
import time
import types
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib.serversessions import ServerSessions  # noqa: E402


class AskTimerTests(unittest.TestCase):
    def test_one_who_just_left_is_waited_for(self):
        """An ask isn't denied while the one who'd answer it dropped off just now (a host restarting, their
        connection back in a moment), only once they've been gone a while (BaudeInternal#323)."""
        server = object.__new__(ServerSessions)
        server.lock, server.log, server.changed = threading.RLock(), lambda *_: None, lambda: None
        said = []
        proc = types.SimpleNamespace(respond=lambda rid, answer: said.append(answer["behavior"]))
        s = types.SimpleNamespace(id="s1", asks={"r1": {"request": {"tool_name": "mcp__cua_repl__js", "input": {}}}},
                                  proc=proc, viewers=set(), meta={"ask_timeout": 0.05, "ask_default": "deny"},
                                  answerer_left=time.monotonic())
        with server.lock:
            server.ask_timer(s, proc, "r1")
        time.sleep(0.4)
        self.assertEqual(said, [], "they left just now: waited for")
        s.answerer_left = time.monotonic() - 10_000
        time.sleep(0.3)
        self.assertEqual(said, ["deny"], "gone long since: denied as before")


if __name__ == "__main__":
    unittest.main()
