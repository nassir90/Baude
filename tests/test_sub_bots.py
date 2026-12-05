"""Sub-Bots (BaudeInternal#451): a Bot's chat promoted to a Bot of its own, under its Bot: its parent Bot found up its
spawned_by chain (listed as its bot_of), never auto-archived as a Bot's finished chat is."""
import os
import sys
import types
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib.serverstate import Session  # noqa: E402
from baudelib.serversessions import ServerSessions  # noqa: E402

PARENT, SUB, CHAT = ("11111111-1111-4111-8111-11111111111" + c for c in "abc")


def session(server, sid, meta):
    s = Session.__new__(Session)
    s.meta, s.server = {"id": sid, **meta}, server
    server.sessions[sid] = s
    return s


class SubBots(unittest.TestCase):
    def setUp(self):
        self.server = types.SimpleNamespace(me={"id": "h1"}, sessions={})
        self.parent = session(self.server, PARENT, {"bot": {"name": "Juniper"}})
        self.sub = session(self.server, SUB, {"bot": {"name": "Release QA"}, "spawned_by": PARENT,
                                              "bot_of": {"id": PARENT, "name": "Juniper", "host": "h1"}})
        self.chat = session(self.server, CHAT, {"spawned_by": SUB})

    def test_parent_bot(self):
        self.assertEqual(self.sub.parent_bot()["id"], PARENT)
        self.assertEqual(self.sub.parent_bot()["name"], "Juniper")
        self.assertIsNone(self.parent.parent_bot(), "a Bot of no Bot's")
        self.assertIsNone(self.chat.parent_bot(), "a chat, not a Bot")
        self.assertEqual(self.chat.bot_of()["id"], SUB, "a sub-Bot's own chats are its")

    def test_never_auto_archived(self):
        saved = []
        host = types.SimpleNamespace(save=saved.append, changed=lambda: None, at_work=lambda s: False)
        ServerSessions.bot_child_finished(host, self.sub, followed=False)
        self.assertNotIn("bot_child_archive_at", self.sub.meta)
        self.assertFalse(saved)


    def test_promoted_off_the_clock_and_not_swept(self):
        """One promoted while on its archive clock (a Bot's finished chat): the sweep leaves it be."""
        self.sub.meta.update(bot_child_done=True, bot_child_archive_at=0)
        host = types.SimpleNamespace(sessions=self.server.sessions, at_work=lambda s: False, save=lambda s: None,
                                     changed=lambda: None, log=lambda *a: None)
        ServerSessions.archive_bot_children(host)
        self.assertFalse(self.sub.meta.get("archived"))

if __name__ == "__main__":
    unittest.main()
