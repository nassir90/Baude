"""A Bot's docs through running hosts, including earlier memory and path safety."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import unittest
from unittest import mock

from baudelib import docsreview, meshtools, wire
from baudelib.server import Server
from baudelib.serverstate import bot_dir


class BotDocsTests(unittest.TestCase):
    def test_docs_as_notebooks(self):
        """A Bot's docs are one of its host's notebooks for Record (#356): its pages as Record's (Guide.md,
        Guide/Style.md: Guide, Guide:Style), and Record's changes to it written to its files."""
        with tempfile.TemporaryDirectory(prefix="baude-docs-") as tmp, \
                mock.patch.dict(os.environ, {"RECORD_DATA": os.path.join(tmp, "record")}):
            srv = Server(state_dir=os.path.join(tmp, "state"), name="docs-host", log=lambda _t: None,
                         socket_path=os.path.join(tmp, "host.sock"))
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            ch, _ = wire.connect_local(srv.socket_path)
            number = 0

            def ask(**msg):
                nonlocal number
                number += 1
                ch.send({**msg, "req": number})
                while (got := ch.reply()) is not None:
                    if got.get("req") == number:
                        return got
                self.fail("host closed")

            try:
                cwd = os.path.join(tmp, "work")
                os.mkdir(cwd)
                sid = ask(op="start", prompt="", cwd=cwd, draft=True)["session"]["id"]
                ask(op="bot", session=sid, bot={"name": "Helper"})
                ask(op="bot_docs", session=sid, action="write", path="Guide.md", text="# Guide")
                ask(op="bot_docs", session=sid, action="write", path="Guide/Style.md", text="# Style")
                listed = ask(op="notes")
                book = next(b for b in listed["notebooks"] if b["id"] == "bot:" + sid)
                self.assertEqual(book["name"], "Helper (Bot)")
                self.assertEqual(book["pages"], {"Home": "", "Guide": "# Guide", "Guide:Style": "# Style"})
                self.assertIn("bot:" + sid, listed["ids"])
                got = ask(op="notes", action="write", changes=[{"id": "bot:" + sid, "pages": {
                    "Guide:Style": "# Style\nplain", "Guide:New": "new", "Guide": None}}])
                self.assertIn("bot:" + sid, got["done"])
                self.assertEqual(ask(op="bot_docs", session=sid, action="read", path="Guide/Style.md")["text"],
                                 "# Style\nplain")
                self.assertEqual(ask(op="bot_docs", session=sid, action="read", path="Guide/New.md")["text"], "new")
                self.assertEqual(ask(op="bot_docs", session=sid, action="read", path="Guide.md")["op"], "error")
                ask(op="memory", session=sid, text="The owner likes short PRs.")
                told = srv.child_told({"id": sid, "name": "Helper"})
                self.assertIn("child of the Bot Helper", told)
                self.assertIn("<memory>\nThe owner likes short PRs.\n</memory>", told)
                self.assertNotIn("<memory>", srv.child_told({"id": "elsewhere", "name": "Far"}))
            finally:
                ch.close()
                srv.shutdown()

    def test_docs(self):
        with tempfile.TemporaryDirectory(prefix="baude-docs-") as tmp:
            srv = Server(state_dir=os.path.join(tmp, "state"), name="docs-host", log=lambda _t: None,
                         socket_path=os.path.join(tmp, "host.sock"))
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            ch, _ = wire.connect_local(srv.socket_path)
            number = 0

            def ask(**msg):
                nonlocal number
                number += 1
                ch.send({**msg, "req": number})
                while (got := ch.reply()) is not None:
                    if got.get("req") == number:
                        return got
                self.fail("host closed")

            try:
                cwd = os.path.join(tmp, "work")
                os.mkdir(cwd)
                sid = ask(op="start", prompt="", cwd=cwd, draft=True)["session"]["id"]
                self.assertNotEqual(ask(op="bot", session=sid, bot={"name": "Test Bot"})["op"], "error")
                folder = bot_dir(srv.state_dir, srv.sessions[sid].meta)
                legacy = os.path.join(folder, "memory.md")
                os.remove(os.path.join(folder, "docs", "Home.md"))  # (an older Bot before docs existed)
                with open(legacy, "w") as f:
                    f.write("kept memory")
                self.assertEqual(ask(op="memory", session=sid)["text"], "kept memory")
                self.assertFalse(os.path.exists(legacy))
                self.assertEqual(ask(op="bot_docs", session=sid, action="read", path="Home.md")["text"],
                                 "kept memory")
                self.assertEqual(ask(op="bot_docs", session=sid, action="write", path="guide/style.md",
                                     text="Use concise PRs")["text"], "Use concise PRs")
                entries = ask(op="bot_docs", session=sid, action="list")["entries"]
                self.assertIn({"path": "guide/style.md", "directory": False}, entries)
                self.assertIn({"path": "guide", "directory": True}, entries)
                def review(action, **fields):
                    return ask(op="bot_docs", session=sid, action=action, review=True, **fields)

                style = "guide/style.md"
                self.assertEqual(review("list")["changes"], {"Home.md": "edited", style: "added"})
                added = review("read", path=style)
                self.assertEqual(added["change"], "added")
                self.assertIsNone(review("review", path=style, revision=added["revision"], decision=True)["change"])
                file = Path(folder, "docs", style)
                file.write_text("First change\nUse concise PRs\nSecond change")
                changed = review("read", path=style)
                self.assertEqual(changed["seen"], "Use concise PRs")
                self.assertEqual(review("review", path=style, revision=added["revision"], text="", seen="")["op"], "error")
                partial = review("review", path=style, revision=changed["revision"], text=changed["text"],
                                 seen="First change\nUse concise PRs")
                self.assertEqual(partial["change"], "edited")
                review("review", path=style, revision=partial["revision"], text=partial["seen"], seen=partial["seen"])
                renamed = "guide/review.md"
                file.rename(file.with_name("review.md"))
                self.assertEqual(review("list")["changes"][renamed], "moved")
                moved = review("read", path=renamed)
                self.assertEqual(moved["from"], style)
                review("review", path=renamed, revision=moved["revision"], decision=False)
                self.assertTrue(file.exists())
                self.assertFalse(file.with_name("review.md").exists())
                file.unlink()
                removed = review("read", path=style)
                self.assertEqual(removed["change"], "removed")
                review("review", path=style, revision=removed["revision"], decision=False)
                self.assertEqual(file.read_text(), "First change\nUse concise PRs")
                self.assertEqual(review("list")["changes"], {"Home.md": "edited"})
                history = subprocess.check_output(["git", "-C", folder, "log", "--format=%s", "--", "docs"],
                                                  text=True)
                self.assertIn("Update Bot docs", history)
                for path in ("../memory.seen.md", "/tmp/escape", "guide/../../escape", "guide//escape"):
                    self.assertEqual(ask(op="bot_docs", session=sid, action="write", path=path, text="bad")["op"],
                                     "error")
                os.symlink(tmp, os.path.join(folder, "docs", "outside"))
                self.assertEqual(ask(op="bot_docs", session=sid, action="write", path="outside/escape",
                                     text="bad")["op"], "error")
                outside = os.path.join(tmp, "outside.txt")
                with open(outside, "w") as f:
                    f.write("safe")
                os.symlink(outside, os.path.join(folder, "docs", "guide", "style.md.new"))
                self.assertEqual(ask(op="bot_docs", session=sid, action="write", path="guide/style.md",
                                     text="Updated")["text"], "Updated")
                with open(outside) as f:
                    self.assertEqual(f.read(), "safe")
                remote = Server(state_dir=os.path.join(tmp, "remote-state"), name="remote-host",
                                log=lambda _t: None, socket_path=os.path.join(tmp, "remote.sock"))
                threading.Thread(target=remote.serve_forever, daemon=True).start()
                try:
                    remote.mesh.link({"via": "unix", "path": srv.socket_path})
                    end = time.monotonic() + 10
                    while srv.me["id"] not in remote.mesh.hops and time.monotonic() < end:
                        time.sleep(0.05)
                    self.assertIn(srv.me["id"], remote.mesh.hops)
                    lineage = {"id": sid, "name": "Test Bot", "host": srv.me["id"]}
                    with mock.patch.dict(os.environ, {"BAUDE_BOT_OF": json.dumps(lineage)}):
                        child = meshtools.Mesh("remote-child", remote.socket_path)
                        self.assertEqual(child.bot_docs({"action": "read", "path": "guide/style.md"})["text"],
                                         "Updated")
                        task = child.set_task({"name": "Remote request", "runtime": "python",
                                               "script": "print('ok')\n"})
                        self.assertIn(task["id"], [t["id"] for t in child.tasks({})])
                        self.assertIn(task["id"], [t["id"] for t in ask(op="tasks", session=sid)["tasks"]])
                        self.assertEqual(child.run_task({"id": task["id"], "wait": True})["run"]["status"], "done")
                finally:
                    remote.shutdown()
            finally:
                ch.close()
                srv.shutdown()


class HomeMigrationTests(unittest.TestCase):
    """A Bot's memory, docs/memory.md till now (its folder's memory.md before that), becomes its docs' Home
    (docs/Home.md) as its host starts or its docs are next used: nothing lost, done once."""

    def folder(self, tmp, memory=None, home=None, legacy=None, seen=None):
        folder = Path(tmp, "bot")
        Path(folder, "docs").mkdir(parents=True)
        for path, text in ((Path(folder, "docs", "memory.md"), memory), (Path(folder, "docs", "Home.md"), home),
                           (Path(folder, "memory.md"), legacy)):
            if text is not None:
                path.write_text(text)
        if seen is not None:
            Path(folder, "docs.seen.json").write_text(json.dumps(seen))
        return str(folder)

    def migrated(self, folder):
        for _ in range(2):  # (twice: the second does nothing)
            Server.docs_folder(folder)
        self.assertFalse(os.path.exists(os.path.join(folder, "docs", "memory.md")))
        self.assertFalse(os.path.exists(os.path.join(folder, "memory.md")))
        return Path(folder, "docs", "Home.md").read_text()

    def test_memory_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = self.folder(tmp, memory="Likes short PRs.\n")
            self.assertEqual(self.migrated(folder), "Likes short PRs.\n")
            log = subprocess.check_output(["git", "-C", folder, "log", "--format=%s"], text=True).split("\n")
            self.assertEqual([line for line in log if line], ["Update Bot docs"])  # (once)

    def test_blank_home(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(self.migrated(self.folder(tmp, memory="kept", home="\n  \n")), "kept")

    def test_both_merged(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(self.migrated(self.folder(tmp, memory="memory\n", home="# Home\nnotes\n")),
                             "memory\n\n# Home\nnotes\n")

    def test_legacy_folder_memory(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(self.migrated(self.folder(tmp, legacy="older")), "older")

    def test_stray_write_folded(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = self.folder(tmp, memory="memory")
            self.migrated(folder)
            Path(folder, "docs", "memory.md").write_text("an old prompt's note")
            self.assertEqual(self.migrated(folder), "an old prompt's note\n\nmemory")
            Path(folder, "docs", "memory.md").write_text("an old prompt's note\n\nmemory")
            self.assertEqual(self.migrated(folder), "an old prompt's note\n\nmemory")  # (the same: not twice)

    def test_seen_entry_dropped(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = self.folder(tmp, memory="m", home="", seen={"Home.md": "", "memory.md": "m", "Guide.md": "g"})
            self.migrated(folder)
            self.assertEqual(json.loads(Path(folder, "docs.seen.json").read_text()), {"Guide.md": "g"})
            Path(folder, "docs", "Guide.md").write_text("g")
            self.assertEqual(docsreview.Review(Path(folder, "docs")).changes(), {})

    def test_host_start(self):
        """Every Bot's migrated as its host starts."""
        with tempfile.TemporaryDirectory(prefix="baude-docs-") as tmp:
            state = os.path.join(tmp, "state")
            srv = Server(state_dir=state, name="docs-host", log=lambda _t: None,
                         socket_path=os.path.join(tmp, "host.sock"))
            cwd = os.path.join(tmp, "work")
            os.mkdir(cwd)
            s = srv.start({"prompt": "", "cwd": cwd, "draft": True})
            s.meta.pop("draft", None)  # (written in: kept)
            srv.set_bot(s, {"name": "Helper"})
            folder = bot_dir(state, s.meta)
            os.remove(os.path.join(folder, "docs", "Home.md"))
            Path(folder, "docs", "memory.md").write_text("from before")
            srv.shutdown()
            again = Server(state_dir=state, name="docs-host", log=lambda _t: None,
                           socket_path=os.path.join(tmp, "host.sock"))
            try:
                self.assertEqual(Path(folder, "docs", "Home.md").read_text(), "from before")
                self.assertFalse(os.path.exists(os.path.join(folder, "docs", "memory.md")))
                self.assertEqual(again.bot_memory(again.sessions[s.id])["path"], os.path.join(folder, "docs", "Home.md"))
            finally:
                again.shutdown()


if __name__ == "__main__":
    unittest.main()
