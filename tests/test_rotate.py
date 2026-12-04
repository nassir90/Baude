"""A Bot's conversation rotated, or demoted to a chat of its own (BaudeInternal#373), end to end on a host: the thread
listed as it was, the Bot afresh; what's read of the transcript carried over, not read again (#438)."""
import os
import sys
import tempfile
import threading
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
TMP = os.path.realpath(tempfile.mkdtemp(prefix="baude-rotate-"))
for var, sub in (("HOME", "home"), ("XDG_DATA_HOME", "xdg-data"), ("XDG_CONFIG_HOME", "xdg-config"),
                 ("XDG_CACHE_HOME", "xdg-cache"), ("XDG_STATE_HOME", "xdg-state"), ("CLAUDE_CONFIG_DIR", "claude")):
    os.environ[var] = os.path.join(TMP, sub)
    os.makedirs(os.environ[var], exist_ok=True)
os.environ["BAUDE_RUNTIME_DIR"] = tempfile.mkdtemp(prefix="bdr-", dir="/tmp")
os.environ.update(BAUDE_SSH="false", BAUDE_MENU_BAR="0", BAUDE_UPDATE="0", BAUDE_GH="")

from baudelib import wire  # noqa: E402
from baudelib.server import Server  # noqa: E402


class Head:
    def __init__(self, path):
        self.ch, _ = wire.connect_local(path)
        self.req = 0

    def ask(self, msg, timeout=30):
        self.req += 1
        self.ch.sock.settimeout(timeout)
        self.ch.send({**msg, "req": self.req})
        while (r := self.ch.reply()) is not None:
            if r.get("req") == self.req:
                return r
        raise AssertionError(f"no answer to {msg['op']}")


import json  # noqa: E402
import uuid  # noqa: E402


class Rotate(unittest.TestCase):
    def setUp(self):
        self.folder = os.path.join(TMP, "work")
        os.makedirs(self.folder, exist_ok=True)
        self.host = Server(state_dir=os.path.join(TMP, "state"), name="Studio", log=self.said.append,
                           socket_path=os.path.join(os.environ["BAUDE_RUNTIME_DIR"], "studio.sock"))
        threading.Thread(target=self.host.serve_forever, daemon=True).start()
        self.head = Head(self.host.socket_path)
        self.bot = self.head.ask({"op": "start", "prompt": "", "cwd": self.folder, "attach": True})["session"]["id"]
        self.assertEqual(self.head.ask({"op": "bot", "session": self.bot, "bot": {"name": "Fern"}})["op"], "bot_set")
        s = self.host.sessions[self.bot]
        path = os.path.join(TMP, "transcript.jsonl")
        with open(path, "w") as f:
            for i in range(40):
                f.write(json.dumps({"type": "user" if i % 2 == 0 else "assistant", "uuid": str(uuid.uuid4()),
                                    "timestamp": "2026-12-04T00:00:00Z", "message": {
                                        "role": "user" if i % 2 == 0 else "assistant",
                                        "content": [{"type": "text", "text": "Plan the release " * 5}]}}) + "\n")
        with self.host.lock:
            s.meta["path"] = path
            self.host.rescan(s)
        self.scan = s.scan

    said = []

    def tearDown(self):
        self.host.stopped.set()

    def test_demote_carries_the_scan_over(self):
        got = self.head.ask({"op": "rotate", "session": self.bot, "demote": True})
        self.assertEqual(got["op"], "rotated", got)
        thread = self.host.sessions[got["thread"]["id"]]
        self.assertIs(thread.scan, self.scan, "what was read of it carried over, not read again (#438)")
        self.assertEqual(thread.meta.get("spawned_by"), self.bot)
        self.assertNotIn("archived", thread.meta)
        self.assertTrue(got["thread"].get("title"), got["thread"])
        bot = self.host.sessions[self.bot]
        self.assertIsNone(bot.transcript(), "the Bot afresh")


if __name__ == "__main__":
    unittest.main()
