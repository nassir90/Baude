"""baudelib.shared: skill pages found and written out, others' folders left alone, gone ones taken away."""
import os
import tempfile
import unittest

from baudelib import shared


class SharedSkills(unittest.TestCase):
    def test_skills_and_export(self):
        pages = {
            "Home.md": "# Shared\n",
            "Skills/Mesh ops.md": "---\ndescription: Reach the mesh's hosts\n---\n# Mesh ops\nssh in.\n",
            "Skills/Mesh ops/hosts.md": "a list\n",
            "Deploying.md": "no header\n",
        }
        found = shared.skills(pages)
        self.assertEqual(list(found), ["mesh-ops"])
        self.assertTrue(found["mesh-ops"]["SKILL.md"].startswith("---\nname: mesh-ops\ndescription: Reach"))
        self.assertIn("hosts.md", found["mesh-ops"])
        with tempfile.TemporaryDirectory() as d:
            folder, manifest = os.path.join(d, "skills"), os.path.join(d, "m.json")
            os.makedirs(os.path.join(folder, "theirs"))
            shared.export({**found, "theirs": {"SKILL.md": "x"}}, [folder], manifest)
            self.assertTrue(os.path.isfile(os.path.join(folder, "mesh-ops", "SKILL.md")))
            self.assertFalse(os.path.exists(os.path.join(folder, "theirs", "SKILL.md")))  # (not ours: left alone)
            shared.export({}, [folder], manifest)
            self.assertFalse(os.path.exists(os.path.join(folder, "mesh-ops")))
            self.assertTrue(os.path.isdir(os.path.join(folder, "theirs")))

    def test_unreached_keeps_what_was_read(self):
        with tempfile.TemporaryDirectory() as d:
            class Server:
                state_dir, log = d, staticmethod(lambda *_: None)
            sh = shared.Shared(Server())
            sh.soon = lambda: None
            sh.pages, sh.where, sh.session = {"Home.md": "x"}, None, None
            sh.find = lambda: (None, False)  # (the mesh not linked yet)
            sh.refresh()
            self.assertEqual(sh.pages, {"Home.md": "x"})
            sh.find = lambda: (None, True)  # (every member answered: there's none)
            sh.refresh()
            self.assertEqual(sh.pages, {})


if __name__ == "__main__":
    unittest.main()


class SharedOnAHost(unittest.TestCase):
    def test_librarian_docs_told_listed_and_exported(self):
        """A host with a Librarian: its docs Record's Shared notebook, every chat told their pages, its skill pages
        written out (into a HOME of the test's own)."""
        import threading
        from unittest import mock
        from baudelib import wire
        from baudelib.server import Server
        with tempfile.TemporaryDirectory(prefix="baude-shared-", ignore_cleanup_errors=True) as tmp, \
                mock.patch.dict(os.environ, {"RECORD_DATA": os.path.join(tmp, "record"), "HOME": tmp,
                                             "CODEX_HOME": os.path.join(tmp, "codex")}):
            srv = Server(state_dir=os.path.join(tmp, "state"), name="shared-host", log=lambda _t: None,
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
                ask(op="bot", session=sid, bot={"name": "Librarian"})
                ask(op="bot_docs", session=sid, action="write", path="Deploying.md", text="# Deploying")
                ask(op="bot_docs", session=sid, action="write", path="Skills/Release notes.md",
                    text="---\ndescription: Write the release notes\n---\nHow.")
                srv.shared.refresh()
                told = srv.shared.told()
                self.assertIn("Deploying", told)
                self.assertIn("Skills/Release notes", told)
                for folder in (os.path.join(tmp, ".claude", "skills"), os.path.join(tmp, "codex", "skills")):
                    with open(os.path.join(folder, "release-notes", "SKILL.md")) as f:
                        self.assertIn("description: Write the release notes", f.read())
                book = next(b for b in ask(op="notes")["notebooks"] if b["id"] == "bot:" + sid)
                self.assertEqual(book["name"], shared.NOTEBOOK)
            finally:
                ch.close()
                srv.shutdown()
