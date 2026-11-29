"""A chat archived keeps what the person wrote back to its asks (BaudeInternal#406): an ask answered in words and not
yet taken by the chat (Pending) is stopped with its words kept, not let go of; one waiting, stopped; one the chat's
taken its answer to, let go of."""
import os
import sys
import tempfile
import threading
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib.inbox import Inbox  # noqa: E402


class FakeServer:
    def __init__(self):
        self.state_dir = tempfile.mkdtemp(prefix="bd-inbox-archive-")
        self.sessions, self.conns, self.lock = {}, [], threading.RLock()

    def on_change(self):
        pass


def ask(aid, status, **kw):
    return {"id": aid, "session": "chat", "run": None, "status": status, "at": 1.0, "versions": [{"n": 1, "at": 1.0,
            "body": "Which?", "pictures": [], "buttons": ["A"]}], "proposal": None, "sent_to": None, **kw}


class ArchiveTests(unittest.TestCase):
    def test_archive_keeps_written_answers(self):
        inbox = Inbox(FakeServer())
        said = {"id": "c1", "text": "Go with the second one, and keep the old name", "at": 2.0, "pending": True}
        inbox.asks = {
            "a0000000-0000-4000-8000-000000000001": ask("a0000000-0000-4000-8000-000000000001", "waiting"),
            "a0000000-0000-4000-8000-000000000002": ask("a0000000-0000-4000-8000-000000000002", "answered",
                                                        _tell=True, comments=[dict(said)],
                                                        answer={"button": -1, "text": said["text"], "at": 2.0}),
            "a0000000-0000-4000-8000-000000000003": ask("a0000000-0000-4000-8000-000000000003", "answered"),
        }
        inbox.chat_gone("chat")
        a = inbox.asks
        self.assertEqual(a["a0000000-0000-4000-8000-000000000001"]["status"], "stopped")
        pending = a.get("a0000000-0000-4000-8000-000000000002")
        self.assertIsNotNone(pending, "what the person wrote back, not yet taken: kept")
        self.assertEqual(pending["status"], "stopped")
        self.assertEqual(pending["comments"][0]["text"], said["text"])
        self.assertNotIn("_tell", pending, "not told a chat that's gone")
        self.assertNotIn("a0000000-0000-4000-8000-000000000003", a, "taken already: let go of")

    def test_deliver_to_an_archived_chat_keeps_it(self):
        class Chat:
            id, deleting, busy, meta = "chat", False, False, {"archived": True}
        srv = FakeServer()
        srv.sessions["chat"] = Chat()
        inbox = Inbox(srv)
        aid = "a0000000-0000-4000-8000-000000000004"
        inbox.asks = {aid: ask(aid, "answered", _tell=True, comments=[{"id": "c", "text": "Yes, ship it", "at": 2.0,
                                                                         "pending": True}])}
        inbox.deliver()
        self.assertEqual(inbox.asks[aid]["status"], "stopped", "archived before it was told: stopped, kept")
        self.assertEqual(inbox.asks[aid]["comments"][0]["text"], "Yes, ship it")


if __name__ == "__main__":
    unittest.main()
