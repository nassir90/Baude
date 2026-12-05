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

    def test_old_hosts_answer_and_unreached_back_off(self):
        """A member on code from before the Shared notebook answers bot_docs with an error: it's answered (none there),
        not out of reach, so the host isn't left unsure and asking every member again every AGAIN_S. One out of
        reach is asked again later each time in a row, never sooner than AGAIN_S, never later than REFRESH_S. Each
        member's asked on one connection, its list and Home both."""
        from unittest import mock
        with tempfile.TemporaryDirectory() as d:
            channels = []

            class Ch:
                def __init__(self, member):
                    self.member, self.sent, self.sock = member, [], mock.Mock()
                    channels.append(self)

                def send(self, msg):
                    self.sent.append(msg)

                def reply(self):
                    msg = self.sent[-1]
                    if self.member == "old":
                        return {"op": "error", "req": msg["req"], "error": "no session shared"}
                    return {"op": "bot_docs", "req": msg["req"], "entries": [], "text": ""}

                def close(self):
                    pass

            gone = {"down"}

            class Mesh:
                lock, outs = mock.MagicMock(), []
                hops = {"old": 1, "empty": 1}

                @staticmethod
                def channel(member, timeout=10):
                    if member in gone:
                        raise OSError("not reachable")
                    return Ch(member), {}

            class Server:
                state_dir, log, mesh, me = d, staticmethod(lambda *_: None), Mesh, {"id": "me"}
            sh = shared.Shared(Server())
            self.assertEqual(sh.find(), (None, True), "an old host's error is an answer")
            self.assertFalse(shared.old_host(ValueError("OSError: git failed")))
            self.assertEqual(len(channels), 2, "one connection a member")
            self.assertEqual([len(c.sent) for c in channels], [2, 2])
            Mesh.hops = {"old": 1, "down": 1}
            self.assertEqual(sh.find(), (None, False), "one out of reach: unsure")
            waits = []
            with mock.patch.object(shared.threading, "Timer", lambda s, _f: waits.append(s) or mock.Mock()):
                for _ in range(8):
                    sh.soon()
            self.assertEqual(waits[:4], [shared.AGAIN_S, shared.AGAIN_S * 2, shared.AGAIN_S * 4, shared.AGAIN_S * 8])
            self.assertTrue(all(w < shared.REFRESH_S for w in waits), waits)
            sh.keep({}, None)
            self.assertEqual(sh.misses, 0, "reached: back to AGAIN_S")

    def test_version_docs_runs_git_only_when_docs_changed(self):
        """Reading a Bot's docs (bot_docs list and read, as every host's Shared refresh and Memory page do) doesn't run
        git add and git diff each time: only once the docs folder changed."""
        import subprocess
        import time
        from unittest import mock
        from baudelib.serverrun import ServerRunning
        with tempfile.TemporaryDirectory() as folder:
            os.makedirs(os.path.join(folder, "docs"))
            page = os.path.join(folder, "docs", "Home.md")
            with open(page, "w") as f:
                f.write("one")
            real, runs = subprocess.run, []

            def run(args, **kw):
                runs.append(args[3] if args[:1] == ["git"] and len(args) > 3 else args)
                return real(args, **kw)
            with mock.patch("baudelib.serverrun.subprocess.run", run):
                ServerRunning.version_docs(folder)
                first = len(runs)
                self.assertIn("add", runs)
                for _ in range(5):
                    ServerRunning.version_docs(folder)
                self.assertEqual(len(runs), first, "unchanged: no git")
                time.sleep(0.01)
                with open(page, "w") as f:
                    f.write("two, longer")
                ServerRunning.version_docs(folder)
                self.assertGreater(len(runs), first, "changed: kept again")
                log = real(["git", "-C", folder, "log", "--oneline"], capture_output=True, text=True).stdout
                self.assertEqual(len(log.splitlines()), 2)
                os.remove(page)
                n = len(runs)
                ServerRunning.version_docs(folder)
                self.assertGreater(len(runs), n, "a page taken away: kept again")


if __name__ == "__main__":
    unittest.main()


class SharedOnAHost(unittest.TestCase):
    def test_notebook_told_listed_and_exported(self):
        """A host's Shared notebook (no Bot): Record's Shared notebook, every chat told its pages, its skill pages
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
                self.assertIsNone(srv.shared.told())
                ask(op="bot_docs", session=shared.SESSION, action="write", path="Deploying.md", text="# Deploying")
                ask(op="bot_docs", session=shared.SESSION, action="write", path="Skills/Release notes.md",
                    text="---\ndescription: Write the release notes\n---\nHow.")
                srv.shared.refresh()
                told = srv.shared.told()
                self.assertIn("Deploying", told)
                self.assertIn("Skills/Release notes", told)
                for folder in (os.path.join(tmp, ".claude", "skills"), os.path.join(tmp, "codex", "skills")):
                    with open(os.path.join(folder, "release-notes", "SKILL.md")) as f:
                        self.assertIn("description: Write the release notes", f.read())
                book = next(b for b in ask(op="notes")["notebooks"] if b["id"] == "bot:" + shared.SESSION)
                self.assertEqual(book["name"], shared.NOTEBOOK)
                self.assertIn("Deploying", book["pages"])
            finally:
                ch.close()
                srv.shutdown()
