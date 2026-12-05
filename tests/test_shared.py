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
