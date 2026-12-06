"""task_sdk: the SDK's reference reached from a Bot's tools, by every topic a model might ask for (the run's own calls,
each area's, each section's, and ones that aren't there), and the page it serves as tasksdk writes it."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "baudelib", "script"))

import baudetask  # noqa: E402
import baudetask_sdk  # noqa: E402

from baudelib import meshtools, tasksdk  # noqa: E402


class Reference(unittest.TestCase):
    def test_every_topic(self):
        mesh = meshtools.Mesh()
        page = tasksdk.docs()
        heads = [line[3:] for line in page.splitlines() if line.startswith("## ")]
        topics = [None, "", "  ", "nothing-like-this", *heads, *(h.split()[0] for h in heads),
                  *baudetask.__all__, *baudetask_sdk.AREAS]
        for topic in topics:
            got = mesh.task_sdk({} if topic is None else {"topic": topic})
            self.assertIsInstance(got, str)
            self.assertTrue(got.strip(), topic)
        for name in baudetask.__all__:  # (each of the run's calls found by its name)
            self.assertIn(name, mesh.task_sdk({"topic": name}), name)

    def test_page_as_written(self):
        with open(tasksdk.DOCS, encoding="utf-8") as f:
            self.assertEqual(f.read(), tasksdk.docs())


if __name__ == "__main__":
    unittest.main()
