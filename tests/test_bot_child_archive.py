"""Finished Bot children dim and archive unless someone speaks to them again."""
import threading
import time
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from baudelib.serversessions import BOT_CHILD_ARCHIVE_S, ServerSessions


class ArchiveClock(unittest.TestCase):
    def setUp(self):
        self.saved = []
        self.host = SimpleNamespace(lock=threading.RLock(), sessions={}, dirty=False,
                                    save=lambda s: self.saved.append(dict(s.meta)), changed=lambda: None)
        self.child = SimpleNamespace(meta={"spawned_by": "parent", "bot_of": {"id": "bot"}}, busy=False, proc=None)
        self.host.sessions["child"] = self.child

    def test_finished_child_archives_after_ten_minutes(self):
        with patch("baudelib.serversessions.time.time", return_value=1000):
            ServerSessions.bot_child_finished(self.host, self.child, False)
        self.assertEqual(self.child.meta["bot_child_archive_at"], 1000 + BOT_CHILD_ARCHIVE_S)
        self.assertEqual(len(self.saved), 1)
        with patch("baudelib.serversessions.time.time", return_value=1599):
            ServerSessions.archive_bot_children(self.host)
        self.assertFalse(self.child.meta.get("archived"))
        with patch("baudelib.serversessions.time.time", return_value=1600):
            ServerSessions.archive_bot_children(self.host)
        self.assertTrue(self.child.meta["archived"])
        self.assertNotIn("bot_child_archive_at", self.child.meta)
        self.assertTrue(self.host.dirty)

    def test_reply_cancels_clock_permanently(self):
        with patch("baudelib.serversessions.time.time", return_value=1000):
            ServerSessions.bot_child_finished(self.host, self.child, False)
        ServerSessions.bot_child_spoken_to(self.host, self.child)
        self.assertNotIn("bot_child_archive_at", self.child.meta)
        with patch("baudelib.serversessions.time.time", return_value=2000):
            ServerSessions.bot_child_finished(self.host, self.child, False)
            ServerSessions.archive_bot_children(self.host)
        self.assertFalse(self.child.meta.get("archived"))

    def test_only_bot_children_without_followups_are_clocked(self):
        ServerSessions.bot_child_finished(self.host, self.child, True)
        self.assertNotIn("bot_child_archive_at", self.child.meta)
        self.child.meta.pop("bot_of")
        ServerSessions.bot_child_finished(self.host, self.child, False)
        self.assertNotIn("bot_child_archive_at", self.child.meta)

    def test_due_child_in_a_turn_waits(self):
        self.child.meta["bot_child_archive_at"] = time.time() - 1
        self.child.busy = True
        ServerSessions.archive_bot_children(self.host)
        self.assertFalse(self.child.meta.get("archived"))


if __name__ == "__main__":
    unittest.main()
