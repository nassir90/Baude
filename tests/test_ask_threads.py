"""An ask's thread (BaudeInternal#478): the asking chat answers what the person wrote under its ask (reply_ask) in its
thread, short text, the ask waiting on their press again; only the asking chat, and only once the person's written."""
import os
import sys
import tempfile
import threading
import time
import types
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from baudelib import inbox  # noqa: E402


class FakeServer:
    def __init__(self, folder):
        self.state_dir, self.lock, self.sessions, self.conns = folder, threading.RLock(), {}, []
        self.access = types.SimpleNamespace(allowed=lambda *_a: True)
        self.me = {"id": "host-a", "name": "lab-mac"}

    def on_change(self):
        pass


def conn(acting, task=None):
    return types.SimpleNamespace(acting=acting, task=task, origin=None, member=None, gone=False)


class Threads(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.srv = FakeServer(self.tmp.name)
        self.srv.sessions["s1"] = types.SimpleNamespace(id="s1", meta={"bot": {"name": "Juniper"}},
                                                        listing=lambda: {"title": "Deploys"})
        self.srv.sessions["s2"] = types.SimpleNamespace(id="s2", meta={}, listing=lambda: {"title": "Release notes"})
        self.ib = inbox.Inbox(self.srv)
        now = time.time()
        for aid, sid in (("a1", "s1"), ("a2", "s2")):
            self.ib.asks[aid] = {"id": aid, "session": sid, "at": now, "status": "waiting", "answer": None,
                                 "proposal": None, "versions": [{"n": 1, "at": now, "title": "Deploy 2.5?", "body": "b",
                                                                 "buttons": [{"label": "Approve"}], "form": [],
                                                                 "pictures": []}]}

    def tearDown(self):
        self.tmp.cleanup()

    def wrote(self, aid, text, taken=True):
        """The person wrote text under it; taken: its chat's been told (as deliver leaves it)."""
        ask = self.ib.asks[aid]
        ask.setdefault("comments", []).append({"id": "c" + text, "text": text, "at": time.time(), "pending": not taken})
        ask.update(status="answered", replied=1, answer={"button": -1, "text": text})
        if not taken:
            ask["_tell"] = True

    def test_reply_in_the_thread_and_waiting_again(self):
        self.wrote("a1", "Does 2.5 include /cart?")
        self.ib.thread_reply(conn("s1"), {"ask": "a1", "text": "Yes: it's in 2.5."})
        a = self.ib.asks["a1"]
        self.assertEqual(a["status"], "waiting")
        self.assertIsNone(a["answer"])
        self.assertTrue(inbox.needs_you(a), "back on top of the Inbox")
        self.assertEqual(len(a["versions"]), 1, "the same version: nothing proposed changed")
        self.assertEqual([(c.get("by"), c["text"], c["pending"]) for c in a["comments"]],
                         [(None, "Does 2.5 include /cart?", False), ("Juniper", "Yes: it's in 2.5.", False)])
        self.assertNotIn("_tell", a)

    def test_a_chat_without_a_bot_replies_by_its_title(self):
        self.wrote("a2", "Which notes?")
        self.ib.thread_reply(conn("s2"), {"ask": "a2", "text": "The 2.5 ones."})
        self.assertEqual(self.ib.asks["a2"]["comments"][-1]["by"], "Release notes")

    def test_only_the_asking_chat_and_only_after_the_person_wrote(self):
        with self.assertRaises(ValueError):
            self.ib.thread_reply(conn("s1"), {"ask": "a1", "text": "Unasked"})  # (never starts a thread)
        self.wrote("a1", "Why?")
        for other in (conn("s2"), conn(None), conn("s1", task={"run": "r"})):
            with self.assertRaises(ValueError):
                self.ib.thread_reply(other, {"ask": "a1", "text": "Not mine"})
        with self.assertRaises(ValueError):
            self.ib.thread_reply(conn("s1"), {"ask": "a1", "text": "  "})
        self.ib.asks["a1"]["status"] = "withdrawn"
        with self.assertRaises(ValueError):
            self.ib.thread_reply(conn("s1"), {"ask": "a1", "text": "Too late"})

    def test_never_over_what_they_said_since(self):
        """Words written while its chat worked, or a press, not yet taken: the reply's refused, theirs never lost."""
        self.wrote("a1", "Does 2.5 include /cart?")
        self.wrote("a1", "And /about?", taken=False)
        with self.assertRaises(ValueError):
            self.ib.thread_reply(conn("s1"), {"ask": "a1", "text": "Yes."})
        a = self.ib.asks["a1"]
        self.assertTrue(a["comments"][-1]["pending"] and a["_tell"] and a["answer"]["text"] == "And /about?")
        self.wrote("a2", "Which notes?")
        self.ib.asks["a2"].update(answer={"button": 0, "label": "Approve"}, _tell=True)
        with self.assertRaises(ValueError):
            self.ib.thread_reply(conn("s2"), {"ask": "a2", "text": "The 2.5 ones."})
        self.assertEqual(self.ib.asks["a2"]["answer"]["button"], 0)

    def test_a_reply_is_short(self):
        self.wrote("a1", "Long?")
        self.ib.thread_reply(conn("s1"), {"ask": "a1", "text": "x" * 10_000})
        self.assertEqual(len(self.ib.asks["a1"]["comments"][-1]["text"]), inbox.REPLY_MAX)


if __name__ == "__main__":
    unittest.main()
