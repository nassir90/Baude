"""Searching chats' transcripts across the mesh (BaudeInternal#514): a host's search_chats op over its chats' transcripts
(those the asker may read), and meshtools' search_chats over every host's, read on from a hit with read_chat."""
import json
from pathlib import Path
import os
import sys
import tempfile
import threading
import types
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import meshtools, transcripts  # noqa: E402
from baudelib.serverrun import ServerRunning as Server  # noqa: E402


def rec(kind, text, at, tool=False):
    content = [{"type": "tool_use", "id": "t", "name": "Bash", "input": {}}] if tool else [{"type": "text", "text": text}]
    return json.dumps({"type": kind, "timestamp": at, "message": {"content": content}}) + "\n"


def transcript(folder, name, lines):
    path = os.path.join(folder, name)
    with open(path, "w") as f:
        f.write("".join(lines))
    return path


class Search(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.a = transcript(self.dir, "a.jsonl", [
            json.dumps({"type": "summary"}) + "\n",
            rec("user", "Why does the deploy fail?", "2026-12-01T10:00:00Z"),
            rec("assistant", "", "2026-12-01T10:00:01Z", tool=True),
            rec("assistant", "The DEPLOY failed on a missing key.", "2026-12-01T10:00:05Z"),
            rec("user", "Thanks", "2026-12-01T10:01:00Z")])
        self.b = transcript(self.dir, "b.jsonl", [rec("user", "deploy again please", "2026-12-03T09:00:00Z")])

    def test_transcript_hits_newest_first_with_offsets(self):
        m = lambda t: (x := t.lower().find("deploy")) >= 0 and (x, x + 6) or None  # noqa: E731
        hits = transcripts.search(self.a, m, 10)
        self.assertEqual([h["who"] for h in hits], ["assistant", "user"])
        with open(self.a, "rb") as f:
            f.seek(hits[1]["offset"])
            self.assertIn(b"Why does the deploy", f.readline(), "its offset: the start of its line")
        self.assertEqual(len(transcripts.search(self.a, m, 1)), 1)
        self.assertEqual(transcripts.search(self.a, m, 10, since=transcripts.ref_epoch("2026-12-01T10:00:03Z"))[0]["who"],
                         "assistant")
        long = transcript(self.dir, "c.jsonl", [rec("user", "x" * 1000 + "needle" + "y" * 1000, "2026-12-01T00:00:00Z")])
        text = transcripts.search(long, lambda t: (t.find("needle"), t.find("needle") + 6), 5)[0]["text"]
        self.assertTrue(text.startswith("…") and text.endswith("…") and "needle" in text)
        self.assertLess(len(text), 400)

    def host(self, readable):
        sessions = {}
        for sid, path, bot in (("s-a", self.a, None), ("s-b", self.b, {"name": "Juniper"}), ("s-c", self.a, None)):
            sessions[sid] = types.SimpleNamespace(id=sid, meta={"bot": bot} if bot else {},
                                                  listing=lambda sid=sid: {"title": "Chat " + sid},
                                                  transcript=lambda path=path: path)
        return types.SimpleNamespace(lock=threading.Lock(), sessions=sessions,
                                     access=types.SimpleNamespace(allowed=lambda conn, cap, s: s.id in readable))

    def op(self, host, member=None, **msg):
        got = threading.Event()
        out = {}

        def reply(kind, **kw):
            out.update(op=kind, **kw)
            got.set()
        Server.search_chats(host, types.SimpleNamespace(member=member), {"op": "search_chats", **msg}, reply)
        self.assertTrue(got.wait(5))
        return out

    def test_host_op_searches_what_the_asker_may_read(self):
        got = self.op(self.host({"s-a", "s-b"}), query="DEPLOY")
        self.assertEqual(got["op"], "search_chats")
        self.assertEqual([h["session"] for h in got["hits"]], ["s-b", "s-a", "s-a"], "the newest first; s-c unreadable")
        self.assertEqual(got["hits"][0]["bot"], "Juniper")
        self.assertEqual(got["hits"][0]["title"], "Chat s-b")
        self.assertEqual([h["session"] for h in self.op(self.host({"s-a", "s-b"}), query="deploy", bots=True)["hits"]],
                         ["s-b"])
        self.assertEqual(len(self.op(self.host({"s-a", "s-b"}), query=r"deploy\s+again", regex=True)["hits"]), 1)
        self.assertEqual(self.op(self.host({"s-a"}), query="(", regex=True)["op"], "error")
        self.assertEqual(self.op(self.host({"s-a"}), query="(")["op"], "search_chats", "as text, not a pattern")
        self.assertEqual(self.op(self.host({"s-a"}), member="ada", query="a+", regex=True)["op"], "error",
                         "a member's pattern: refused (it could hold the host)")
        self.assertEqual(len(self.op(self.host({"s-a"}), member="ada", query="deploy")["hits"]), 2)

    def test_odd_records_and_empty_matches_never_hits_nor_failures(self):
        odd = transcript(self.dir, "odd.jsonl", [
            json.dumps({"type": "user", "message": "not a dict"}) + "\n",
            json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": 5}]}}) + "\n",
            rec("user", "", "2026-12-01T00:00:00Z"), rec("user", "real", "2026-12-01T00:00:01Z")])
        self.assertEqual([h["text"] for h in transcripts.search(odd, lambda t: (0, 0), 10)], ["real"])

    def test_mesh_tool_asks_every_host_and_says_which_missed(self):
        mesh = meshtools.Mesh.__new__(meshtools.Mesh)
        asked = []
        mesh.places = lambda host=None: [("h1", "Mac", {"via": "local"}), ("h2", "Studio", {"via": "mesh", "host": "h2"}),
                                         ("h3", "Gone", {"via": "mesh", "host": "h3"})]

        def request(where, msg, timeout=30):
            asked.append(msg)
            if where.get("host") == "h3":
                raise OSError("unreachable")
            at = "2026-12-03T00:00:00Z" if where.get("host") == "h2" else "2026-12-01T00:00:00Z"
            return {"hits": [{"session": "s", "offset": 0, "at": at, "who": "user", "text": "x"}]}
        mesh.request = request
        got = mesh.search_chats({"query": "x", "days": 2, "limit": 5})
        self.assertEqual([h["host"] for h in got["hits"]], ["Studio", "Mac"])
        self.assertEqual(got["missed"], [{"host": "Gone", "error": "unreachable"}])
        self.assertTrue(all(m["since"] > 0 and m["limit"] == 5 for m in asked))
        with self.assertRaises(ValueError):
            mesh.search_chats({"query": " "})

    def test_read_chat_reads_on_from_an_offset(self):
        mesh = meshtools.Mesh.__new__(meshtools.Mesh)
        mesh.find = lambda session, host=None: ({"via": "local"}, {})
        data = Path(self.a).read_bytes()
        import base64

        def request(where, msg, timeout=30):
            at = msg["offset"]
            return {"size": len(data), "next": len(data), "data": base64.b64encode(data[at:at + msg["limit"]]).decode()}
        mesh.request = request
        offset = data.index(b'{"type": "user"')
        got = mesh.read_chat({"session": "s-a", "offset": offset, "last": 1})["messages"]
        self.assertEqual(got, [{"who": "user", "text": "Why does the deploy fail?"}])
        self.assertEqual(mesh.read_chat({"session": "s-a", "last": 1})["messages"][0]["text"], "Thanks")


if __name__ == "__main__":
    unittest.main()
