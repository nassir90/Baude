"""What a working chat is doing, as the Inbox's Running says it under its row (BaudeInternal#492): its turn's latest
tool calls in plain words (toolnames.doing), kept by its host as they're called (track) and listed while it works."""
import os
import sys
import time
import types
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import toolnames  # noqa: E402
from baudelib.serversessions import DOING_KEEP, ServerSessions  # noqa: E402


def called(name, inp, parent=None, cid="t1"):
    return {"type": "assistant", "parent_tool_use_id": parent,
            "message": {"content": [{"type": "tool_use", "id": cid, "name": name, "input": inp}]}}


class Doing(unittest.TestCase):
    def test_said_in_plain_words(self):
        self.assertEqual(toolnames.doing("Bash", {"command": "cargo bench", "description": "Run the benchmarks"}),
                         "Run the benchmarks")
        self.assertEqual(toolnames.doing("Bash", {"command": "cargo bench\n--quiet"}), "Bash cargo bench")
        self.assertEqual(toolnames.doing("Read", {"file_path": "/src/tokenizer/fast.rs"}), "Read fast.rs")
        self.assertEqual(toolnames.doing("WebSearch", {"query": "bpe merges"}), "WebSearch bpe merges")
        self.assertEqual(toolnames.doing("mcp__emission__navigate", {"url": "https://example.com"}),
                         toolnames.label("mcp__emission__navigate") + " https://example.com")
        self.assertLessEqual(len(toolnames.doing("Write", {"file_path": "x" * 500})), 200)

    def test_kept_as_called_the_latest_only_and_a_new_turns_afresh(self):
        s = types.SimpleNamespace(doing=[], busy=True, turn_began=time.time() - 5, calls={}, agent_calls={},
                                  tasks={}, agent_tasks={}, background_agents=set())
        host = types.SimpleNamespace()
        for i, (name, inp) in enumerate([("Read", {"file_path": "a.rs"}), ("Grep", {"pattern": "merge"}),
                                         ("Edit", {"file_path": "b.rs"})]):
            self.assertTrue(ServerSessions.track(host, s, called(name, inp, cid=f"t{i}")))
        self.assertEqual([d["text"] for d in s.doing], ["Grep merge", "Edit b.rs"][-DOING_KEEP:])
        ServerSessions.track(host, s, called("Read", {"file_path": "sub.rs"}, parent="t9", cid="t5"))
        self.assertEqual(s.doing[-1]["text"], "Edit b.rs", "a subagent's call: not the chat's line")
        s.turn_began = time.time() + 1  # (its next turn)
        ServerSessions.track(host, s, called("Read", {"file_path": "c.rs"}, cid="t6"))
        self.assertEqual([d["text"] for d in s.doing], ["Read c.rs"])


class Peeks(unittest.TestCase):
    def test_what_its_tools_look_at_kept_and_peeked(self):
        from unittest import mock
        from baudelib import multiplexlink
        from baudelib.serverrun import ServerRunning
        s = types.SimpleNamespace(doing=[], peeks={}, busy=True, turn_began=time.time() - 5, calls={},
                                  agent_calls={}, tasks={}, agent_tasks={}, background_agents=set())
        ServerSessions.track(types.SimpleNamespace(), s, called("mcp__emission__navigate", {"url": "https://x"}))
        ServerSessions.track(types.SimpleNamespace(), s, called("mcp__multiplex__read_terminal", {"terminal": "7.1"},
                                                              cid="t2"))
        ServerSessions.track(types.SimpleNamespace(), s, called("mcp__multiplex__read_terminal",
                                                              {"terminal": "9.1", "host": "studio"}, cid="t3"))
        self.assertEqual(sorted(s.peeks), ["browser", "terminal"])
        self.assertEqual(s.peeks["terminal"]["id"], "7.1", "another host's terminal: not this host's to show")
        screen = "\n".join(f"line {i}" for i in range(20)) + "\n\n"
        with mock.patch.object(multiplexlink, "call", return_value={"screen": screen}) as call:
            got = ServerRunning.peek(types.SimpleNamespace(), {"terminal": s.peeks["terminal"]}, {"id": "nobody"})
        call.assert_called_once_with({"op": "read", "terminal": "7.1"})
        self.assertEqual(got["terminal"], [f"line {i}" for i in range(15, 20)])
        self.assertIsNone(got["browser"], "no Emission running: no picture, nothing started")
        got = ServerRunning.peek(types.SimpleNamespace(), {"browser": {"at": 0}}, {"id": "nobody"})
        self.assertEqual(got, {"browser": None, "terminal": None})

    def test_shared_by_heads_asking_together(self):
        import threading
        from baudelib.serverrun import ServerRunning
        calls = []
        host = types.SimpleNamespace(lock=threading.RLock())
        host.peek = lambda peeks, browser: calls.append(dict(peeks)) or {"browser": None, "terminal": ["x"]}
        for _ in range(3):
            self.assertEqual(ServerRunning.peek_cached(host, "s", {"terminal": {"id": "1.1"}}, {})["terminal"], ["x"])
        self.assertEqual(len(calls), 1, "asked again within PEEK_FRESH_S: the last one's")
        ServerRunning.peek_cached(host, "s", {"terminal": {"id": "1.1"}, "browser": {}}, {})
        self.assertEqual(len(calls), 2, "asked for more than was fetched: fetched again")


if __name__ == "__main__":
    unittest.main()
