#!/usr/bin/env python3
"""An Inbox ask's box's draft kept by its host, as a chat's is (draft_save's ask), end to end on a host process of the
run's own, no GTK: two heads subscribed, each told what the other writes (draft_changed), the ask's listing carrying it
(inbox's draft), a send emptying it once and nothing written before it saved back (stale_draft), the same text and
never two copies of it however many times it goes round, kept over the host's restart, and gone with its ask. A chat
archived keeps what was written in its done asks' boxes; one deleted doesn't.

    python3 tests/test_ask_drafts.py
"""
import os
import sys
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import test_inbox as ti  # noqa: E402  (its host, heads and fake claude: set up as it's imported)
from baudelib.inbox import Inbox  # noqa: E402

WAITS = r'''import baudetask as task
asked = task.inbox("Which name for the bird app?", ["Kestrel", "Merlin"])
task.say("[raised]", asked.id)
task.say("[answered]", asked.wait()["label"])
'''


class Head(ti.Head):
    """A head that keeps every event it's told (draft_changed too), in turn."""

    def ask(self, msg, timeout=30):
        self.req += 1
        self.ch.sock.settimeout(timeout)
        self.ch.send({**msg, "req": self.req})
        while (r := self.ch.reply()) is not None:
            if r.get("req") == self.req:
                return r
            if r.get("req") is None:
                self.events.append(r)
        raise AssertionError(f"no answer to {msg['op']}")

    def told(self, aid):
        """The drafts of aid it's been told since last asked (its events read up to now), oldest first."""
        self.ask({"op": "inbox"})
        got = [e["draft"] for e in self.events if e.get("op") == "draft_changed" and e.get("ask") == aid]
        self.events.clear()
        return got


def main():
    alpha = ti.host("ask-drafts")
    one, two = Head(alpha.socket_path), Head(alpha.socket_path)
    for h in (one, two):
        assert h.ask({"op": "subscribe"})["op"] == "sessions"
    folder = os.path.join(ti.TMP, "bird")
    os.makedirs(folder)
    sid = one.ask({"op": "start", "prompt": "", "cwd": folder, "draft": True})["session"]["id"]
    assert one.ask({"op": "bot", "session": sid, "bot": {"name": "Wren"}})["op"] != "error"
    for h in (one, two):  # (a chat's box: the same machinery, its session's)
        assert h.ask({"op": "attach", "session": sid})["op"] == "attached"
    two.events.clear()
    r = one.ask({"op": "draft_save", "session": sid, "text": "Ask about the name", "epoch": 0, "head": "one"})
    assert r["op"] == "draft_saved" and r["session"] == sid and r["draft"]["text"] == "Ask about the name", r
    two.ask({"op": "inbox"})
    assert [e["draft"]["text"] for e in two.events if e.get("op") == "draft_changed" and e.get("session") == sid] == \
        ["Ask about the name"], "a chat's draft told the other head, as before"
    r = one.ask({"op": "draft_save", "session": sid, "text": "", "epoch": 0, "head": "one", "sent": "chat-send"})
    assert r["draft"]["epoch"] == 1 and r["draft"]["text"] == ""
    assert one.ask({"op": "draft_save", "session": sid, "text": "old", "epoch": 0})["code"] == "stale_draft"
    print("  a chat's box: as before", flush=True)
    rid = ti.start(one, sid, "Name the app", WAITS)
    ask = ti.wait(lambda: next((a for a in ti.asks(one) if a["run"] == rid), None), "the ask listed")
    aid = ask["id"]
    assert "draft" in ask and ask["draft"] is None, "a host that keeps it, nothing written yet"
    one.events.clear()
    two.told(aid)

    save = lambda h, text, epoch=0, **kw: h.ask({"op": "draft_save", "ask": aid, "text": text, "epoch": epoch,  # noqa
                                                 "head": "one" if h is one else "two", **kw})
    r = save(one, "Kestrel, I think")
    assert r["op"] == "draft_saved" and r["ask"] == aid and r["draft"]["text"] == "Kestrel, I think", r
    assert [d["text"] for d in two.told(aid)] == ["Kestrel, I think"], "the other head told"
    assert not one.told(aid), "not told its own save"
    r = save(two, "Kestrel, I think. Or Merlin")
    assert r["draft"]["rev"] == 2
    assert [d["text"] for d in one.told(aid)] == ["Kestrel, I think. Or Merlin"]
    listed = next(a for a in ti.asks(two) if a["id"] == aid)
    assert listed["draft"]["text"] == "Kestrel, I think. Or Merlin", "its listing carries it"
    print("  two heads: each sees the other's draft", flush=True)

    for i in range(6):  # (round and round: always the last write, never one copy after another, #415)
        text = "Kestrel" + "!" * i
        save(one if i % 2 else two, text)
        for h in (one, two):
            h.told(aid)
        for h in (one, two):
            assert next(a for a in ti.asks(h) if a["id"] == aid)["draft"]["text"] == text
    print("  round trips: the last write, once", flush=True)

    r = save(one, "", sent="send-1")
    assert r["draft"]["text"] == "" and r["draft"]["epoch"] == 1, r
    assert [d["epoch"] for d in two.told(aid)] == [1]
    stale = save(two, "Kestrel!!!!! and more", epoch=0)
    assert stale["op"] == "error" and stale["code"] == "stale_draft" and stale["draft"]["epoch"] == 1, stale
    again = save(one, "", sent="send-1")
    assert again["draft"]["rev"] == r["draft"]["rev"], "the same send's save, made again: emptied it once"
    assert save(two, "Merlin, final", epoch=1)["draft"]["text"] == "Merlin, final"
    print("  a send: emptied once, nothing from before it back", flush=True)

    alpha.shutdown()
    time.sleep(1)
    alpha = ti.host("ask-drafts")  # (the same state: its draft kept)
    three = Head(alpha.socket_path)
    kept = next(a for a in ti.asks(three) if a["id"] == aid)
    assert kept["draft"]["text"] == "Merlin, final", kept
    stopped = ti.wait(lambda: next((a for a in ti.asks(three) if a["id"] == aid and a["status"] == "stopped"), None),
                      "the ask stopped (its run ended with the host)")
    assert stopped["draft"]["text"] == "Merlin, final", "stopped: what was written kept"
    assert three.ask({"op": "inbox_remove", "ask": aid})["op"] == "inbox_done"
    gone = three.ask({"op": "draft_save", "ask": aid, "text": "x", "epoch": 1})
    assert gone["op"] == "error", "gone with its ask"
    print("  kept over a restart, gone with its ask", flush=True)
    alpha.shutdown()


class FakeServer:
    def __init__(self):
        import tempfile
        import threading
        self.state_dir = tempfile.mkdtemp(prefix="bd-ask-drafts-")
        self.sessions, self.conns, self.lock = {}, [], threading.RLock()

    def on_change(self):
        pass


def done_ask(aid, text):
    return {"id": aid, "session": "chat", "run": None, "status": "answered", "at": 1.0, "versions": [
        {"n": 1, "at": 1.0, "body": "Which?", "pictures": [], "buttons": ["A"]}], "proposal": None, "sent_to": None,
        "_draft": {"text": text, "rev": 1, "epoch": 0}}


class GoneTests(unittest.TestCase):
    def test_archived_keeps_written_deleted_drops(self):
        a1, a2 = "a0000000-0000-4000-8000-000000000011", "a0000000-0000-4000-8000-000000000012"
        inbox = Inbox(FakeServer())
        inbox.asks = {a1: done_ask(a1, "Half a reply"), a2: done_ask(a2, "  ")}
        inbox.chat_gone("chat")
        self.assertIn(a1, inbox.asks, "archived: what was written in its box kept")
        self.assertNotIn(a2, inbox.asks, "nothing written: let go of")
        inbox.chat_gone("chat", deleted=True)
        self.assertNotIn(a1, inbox.asks, "deleted: gone with it")


if __name__ == "__main__":
    main()
    unittest.main(argv=sys.argv[:1])
