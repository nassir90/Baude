"""Claude's AskUserQuestion as an ask of the Inbox (BaudeInternal#477): its questions put as an ask (one question of
one answer: its options as buttons; more: a form, Answer and Skip), a press answering the call, and the ask closed as
the call's answered in the chat or goes unanswered."""
import os
import sys
import tempfile
import threading
import types
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from baudelib import inbox  # noqa: E402

ONE = {"questions": [{"question": "Where should categories live?", "header": "Store",
                      "options": [{"label": "Org setting", "description": "Next to the dock"},
                                  {"label": "Client only"}]}]}
TWO = {"questions": ONE["questions"] + [{"question": "Which sections fold?", "header": "Folding", "multiSelect": True,
                                         "options": [{"label": "Docked"}, {"label": "Uncategorised"}]}]}


class FakeServer:
    def __init__(self, folder):
        self.state_dir, self.lock, self.sessions, self.conns = folder, threading.RLock(), {}, []
        self.access = types.SimpleNamespace(allowed=lambda *_a: True)
        self.answered = []
        self.me = {"id": "host-a", "name": "lab-mac"}

    def on_change(self):
        pass

    def answer_question(self, sid, rid, answers, said=None):
        self.answered.append((sid, rid, answers, said))


def chat(sid):
    return types.SimpleNamespace(id=sid, meta={}, listing=lambda: {"title": "Categories"})


class QuestionAsks(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.srv = FakeServer(self.tmp.name)
        self.srv.sessions["s1"] = chat("s1")
        self.ib = inbox.Inbox(self.srv)

    def tearDown(self):
        self.tmp.cleanup()

    def asked(self, inp, rid="r1"):
        self.ib.question(self.srv.sessions["s1"], rid, inp)
        return next(a for a in self.ib.asks.values() if a.get("question") == rid)

    def test_one_question_its_options_as_buttons(self):
        a = self.asked(ONE)
        v = a["versions"][-1]
        self.assertEqual(v["title"], "Where should categories live?")
        self.assertEqual([b["label"] for b in v["buttons"]], ["Org setting", "Client only"])
        self.assertEqual(v["form"], [])
        self.assertNotIn("Where should categories live?", v["body"])  # (its title, not said again)
        self.assertNotIn("_question_input", inbox.shown(a))
        self.ib._answer_question(a, {"button": 1})
        self.assertEqual(self.srv.answered, [("s1", "r1", {"Where should categories live?": "Client only"}, None)])
        self.assertEqual(a["status"], "answered")

    def test_more_a_form_answer_and_skip(self):
        a = self.asked(TWO)
        v = a["versions"][-1]
        self.assertEqual([b["label"] for b in v["buttons"]], ["Answer", "Skip"])
        self.assertEqual([f["name"] for f in v["form"]], ["q0", "q0_other", "q1_0", "q1_1", "q1_other"])
        self.ib._answer_question(a, {"button": 0, "values": {"q0": "Org setting", "q1_1": True, "q1_other": "Games"}})
        self.assertEqual(self.srv.answered[-1][2], {"Where should categories live?": "Org setting",
                                                   "Which sections fold?": "Uncategorised, Games"})
        b = self.asked(TWO, "r2")
        self.ib._answer_question(b, {"button": 1})
        self.assertIsNone(self.srv.answered[-1][2])  # (Skip: declined)

    def test_closed_as_its_call_is(self):
        a = self.asked(ONE)
        self.ib.question_closed("s1", "r1", True)
        self.assertEqual(a["status"], "answered")
        b = self.asked(ONE, "r2")
        self.ib.question_closed("s1", "r2", False)
        self.assertEqual(b["status"], "stopped")
        with self.assertRaises(ValueError):
            self.ib._answer_question(b, {"button": 0})

    def test_dismissed_declines_and_tells_nothing(self):
        a = self.asked(ONE)
        self.ib.server.woken = threading.Event()
        self.ib.deliver_soon = lambda: None
        self.ib._find = lambda conn, msg: (a, None)
        self.ib.server.tasks = types.SimpleNamespace(stores={})
        self.ib.dismiss(None, {"ask": a["id"]})
        self.assertEqual(self.srv.answered[-1][2], None)
        self.assertFalse(a.get("_tell"))

    def test_a_bots_answer_answers_the_call(self):
        a = self.asked(ONE)
        self.ib._find = lambda conn, msg: (a, None)
        self.ib.press(None, {"ask": a["id"], "button": 0, "as": "bot-1"})
        self.assertEqual(self.srv.answered[-1][2], {"Where should categories live?": "Org setting"})
        self.assertFalse(a.get("_tell"))

    def test_no_options_no_ask(self):
        self.assertIsNone(inbox.question_version({"questions": [{"question": "Anything else?", "options": []}]}))

    def test_forwarded_to_another_hosts_bot(self):
        """Forward… to a Bot on another host (BaudeInternal#436): the ask kept as sent to it, and what it's to be told
        given back for the head to deliver: the note, the ask, and its host for answer_ask."""
        a = self.asked(ONE)
        a.pop("question")  # (a chat's own ask, not its questions')
        got = self.ib._forwarded(a, {"ask": a["id"], "bot": "bot-9", "bot_host": "host-b", "bot_name": "Fern",
                                     "note": "Use Sonnet for this one"})
        self.assertEqual((a["sent_to"], a["sent_to_name"]), ("bot-9", "Fern"))
        self.assertIn("Use Sonnet for this one", got["deliver"])
        self.assertIn("host-a", got["deliver"])
        self.assertIn(a["id"], got["deliver"])

if __name__ == "__main__":
    unittest.main()
