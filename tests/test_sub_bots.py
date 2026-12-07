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


class SubBotRow(unittest.TestCase):
    """A sub-Bot's row in the left bar, its picture got already (cached from an earlier fill): built, not raised.
    A local named gone in session_row once shadowed the gone() its picture callback calls, so every fill after the
    first stopped at the sub-Bot's row and the chats below it vanished."""

    def test_cached_picture(self):
        import gi
        gi.require_version("Gtk", "4.0")
        gi.require_version("Gdk", "4.0")
        from gi.repository import Gdk, GLib
        import sessionlist
        import sessionsidebar
        r = types.SimpleNamespace(host="h1", label="h1", seen=0, info={"name": "h1"}, request=lambda *a: None)
        info = {"id": SUB, "title": "Release QA", "cwd": "/w", "remote": r, "bot": {"name": "Release QA",
                                                                                   "picture": 1}}
        tex = Gdk.MemoryTexture.new(1, 1, Gdk.MemoryFormat.R8G8B8A8, GLib.Bytes.new(bytes(4)), 4)
        sessionlist.BOT_PICTURES[(SUB, 1)] = tex
        self.addCleanup(sessionlist.BOT_PICTURES.pop, (SUB, 1), None)
        win = types.SimpleNamespace(session_id=None, session_state=lambda: None)
        bar = types.SimpleNamespace(win=win, file_state=lambda i: None, held_tip=lambda i: "", assigned={},
                                    chosen=set(), cut=set(), marks={}, shade_found=lambda t: None,
                                    show_menu=lambda *a: None)
        row = sessionsidebar.SessionSidebar.session_row(bar, info, depth=1, last=True)
        self.assertEqual(row.depth, 1)


if __name__ == "__main__":
    unittest.main()
