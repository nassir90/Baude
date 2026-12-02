"""Demote (BaudeInternal#373): a Bot's conversation made a chat of its own under it (serverrun's demote)."""
import os
import sys
import types
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib.serverrun import ServerRunning  # noqa: E402


class DemoteTests(unittest.TestCase):
    def test_past_thread_becomes_a_chat_under_the_bot(self):
        thread = types.SimpleNamespace(id="t1", meta={"id": "t1", "archived": True, "thread_of": "b1", "seen": {"n": 1},
                                             "fork_from": "old", "bot_of": "other",
                                             "title": "Juniper / Planning the release"})
        saved, said = [], []
        host = types.SimpleNamespace(me={"id": "h1"}, rotate=lambda s, emit=True, anyway=False: thread,
                                     save=saved.append, log=said.append, changed=lambda: None)
        bot = types.SimpleNamespace(id="b1", meta={"bot": {"name": "Juniper"}})
        got = ServerRunning.demote(host, bot)
        self.assertIs(got, thread)
        self.assertNotIn("archived", thread.meta)
        self.assertNotIn("thread_of", thread.meta, "not read-only: a chat as any other")
        self.assertNotIn("fork_from", thread.meta)
        self.assertEqual(thread.meta["bot_of"], {"id": "b1", "name": "Juniper", "host": "h1"})
        self.assertTrue(thread.meta["bot_child_reused"])
        self.assertEqual(thread.meta["spawned_by"], "b1", "nested under the Bot")
        self.assertEqual(thread.meta["title"], "Planning the release", "named as it was")
        self.assertEqual(saved, [thread])


if __name__ == "__main__":
    unittest.main()
