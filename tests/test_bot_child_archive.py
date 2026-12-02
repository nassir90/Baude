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
        self.runs = set()
        self.host = SimpleNamespace(lock=threading.RLock(), sessions={}, dirty=False,
                                    save=lambda s: self.saved.append(dict(s.meta)), changed=lambda: None,
                                    tasks=SimpleNamespace(running_for=lambda sid: sid in self.runs))
        self.host.at_work = lambda s, depth=0: ServerSessions.at_work(self.host, s, depth)
        self.child = self.session("child", {"spawned_by": "parent", "bot_of": {"id": "bot"}})

    def session(self, sid, meta):
        s = SimpleNamespace(id=sid, meta=meta, busy=False, proc=None, asks={}, cmds=[], bg=[])
        s.commands, s.running_tasks = (lambda: s.cmds), (lambda: s.bg)
        self.host.sessions[sid] = s
        return s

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

    def test_child_at_work_is_not_clocked_until_it_stops(self):
        """A finished child still running a command, a background task, a task's run, or a chat it started that is
        at a turn, isn't on the clock (nor shown fading); it is once all of that's done."""
        grandchild = self.session("grand", {"spawned_by": "child"})
        for start, stop in ((lambda: self.child.cmds.append({"id": "c"}), self.child.cmds.clear),
                            (lambda: self.child.bg.append("t"), self.child.bg.clear),
                            (lambda: self.runs.add("child"), self.runs.clear),
                            (lambda: setattr(grandchild, "busy", True), lambda: setattr(grandchild, "busy", False))):
            self.child.meta.pop("bot_child_archive_at", None)
            start()
            with patch("baudelib.serversessions.time.time", return_value=1000):
                ServerSessions.bot_child_finished(self.host, self.child, False)
            self.assertNotIn("bot_child_archive_at", self.child.meta)
            with patch("baudelib.serversessions.time.time", return_value=5000):
                ServerSessions.archive_bot_children(self.host)
            self.assertFalse(self.child.meta.get("archived"))
            stop()
            with patch("baudelib.serversessions.time.time", return_value=5000):
                ServerSessions.archive_bot_children(self.host)
            self.assertEqual(self.child.meta["bot_child_archive_at"], 5000 + BOT_CHILD_ARCHIVE_S)

    def test_clocked_child_back_at_work_comes_off_the_clock(self):
        with patch("baudelib.serversessions.time.time", return_value=1000):
            ServerSessions.bot_child_finished(self.host, self.child, False)
        self.child.busy = True
        with patch("baudelib.serversessions.time.time", return_value=1700):
            ServerSessions.archive_bot_children(self.host)
        self.assertNotIn("bot_child_archive_at", self.child.meta)
        self.assertFalse(self.child.meta.get("archived"))

    def test_users_own_session_under_a_bot_is_never_clocked(self):
        self.child.meta["bot_child_reused"] = True  # (as a draft written in by its user has it)
        with patch("baudelib.serversessions.time.time", return_value=1000):
            ServerSessions.bot_child_finished(self.host, self.child, False)
            ServerSessions.archive_bot_children(self.host)
        self.assertNotIn("bot_child_archive_at", self.child.meta)
        with patch("baudelib.serversessions.time.time", return_value=99999):
            ServerSessions.archive_bot_children(self.host)
        self.assertFalse(self.child.meta.get("archived"))


if __name__ == "__main__":
    unittest.main()
