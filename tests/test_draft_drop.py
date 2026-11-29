"""New chats nobody attached to (drafts): a host drops them, as it drops one its head left, instead of keeping one more
listed for good each time a New session's head went before it opened it. A draft made a Bot is kept."""
import os
import sys
import tempfile
import threading
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
TMP = os.path.realpath(tempfile.mkdtemp(prefix="baude-drafts-"))
for var, sub in (("HOME", "home"), ("XDG_DATA_HOME", "xdg-data"), ("XDG_CONFIG_HOME", "xdg-config"),
                 ("XDG_CACHE_HOME", "xdg-cache"), ("XDG_STATE_HOME", "xdg-state"), ("CLAUDE_CONFIG_DIR", "claude")):
    os.environ[var] = os.path.join(TMP, sub)
    os.makedirs(os.environ[var], exist_ok=True)
os.environ["BAUDE_RUNTIME_DIR"] = tempfile.mkdtemp(prefix="bdr-", dir="/tmp")
os.environ.update(BAUDE_SSH="false", BAUDE_MENU_BAR="0", BAUDE_UPDATE="0", BAUDE_GH="")

from baudelib import server, wire  # noqa: E402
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


def wait(cond, what, timeout=10):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if (got := cond()):
            return got
        time.sleep(0.05)
    raise AssertionError(f"timed out waiting for {what}")


class DraftsDropped(unittest.TestCase):
    def setUp(self):
        self.was, server.DRAFT_S = server.DRAFT_S, 0.3
        name = self.id().rsplit(".", 1)[-1]
        self.host = Server(state_dir=os.path.join(TMP, name), name="Studio", log=lambda _t: None,
                           socket_path=os.path.join(os.environ["BAUDE_RUNTIME_DIR"], f"{name[:40]}.sock"))
        threading.Thread(target=self.host.serve_forever, daemon=True).start()
        self.head = Head(self.host.socket_path)
        self.folder = os.path.join(TMP, "work")
        os.makedirs(self.folder, exist_ok=True)

    def tearDown(self):
        server.DRAFT_S = self.was
        self.host.stopped.set()

    def drafts(self):
        return [s["id"] for s in self.head.ask({"op": "subscribe"})["sessions"] if s.get("draft")]

    def start(self, **more):
        return self.head.ask({"op": "start", "prompt": "", "cwd": self.folder, "draft": True, **more})["session"]["id"]

    def test_never_attached_drafts_go(self):
        made = [self.start() for _ in range(3)]  # (New session three times, its head gone before it opened each)
        self.assertEqual(sorted(self.drafts()), sorted(made))
        wait(lambda: not self.drafts(), "the drafts nobody opened dropped")

    def test_attached_draft_kept_and_bot_draft_kept(self):
        kept = self.start(attach=True)
        bot = self.start()
        self.assertNotEqual(self.head.ask({"op": "bot", "session": bot, "bot": {"name": "Fern"}})["op"], "error")
        lone = self.start()
        wait(lambda: lone not in self.drafts(), "the lone draft dropped")
        self.assertIn(kept, self.drafts(), "its head's on it")
        self.assertIn(bot, self.drafts(), "a Bot now")


if __name__ == "__main__":
    unittest.main()
