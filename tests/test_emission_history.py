"""Emission's history (BaudeInternal#533): a page a row as it's loaded, its title as it comes; what the address bar
offers as something's typed, the site that begins with it first, then by frecency (visits, weighted by how recent)."""
import os
import sys
import tempfile
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import emissionhistory  # noqa: E402


class History(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.h = emissionhistory.History(self.tmp.name, "profile-1")

    def tearDown(self):
        self.h.close()
        self.tmp.cleanup()

    def test_only_the_webs_pages_kept_with_their_titles(self):
        for url in ("about:blank", "data:text/html,hi", "file:///etc/hosts", "emission://home"):
            self.h.note(url, "x")
        self.h.note("https://github.com/", "")
        self.h.note("https://github.com/", "GitHub", visit=False)
        self.assertEqual(self.h.suggest("git"), [{"url": "https://github.com/", "title": "GitHub"}])
        self.assertEqual(self.h.suggest("about"), [])
        self.assertEqual(self.h.suggest(" "), [])

    def test_the_site_typed_first_then_frecency(self):
        now = time.time()
        self.h.note("https://docs.github.com/en/actions", "GitHub Actions docs", now)
        for _ in range(5):
            self.h.note("https://news.ycombinator.com/item?id=1", "Show HN: github of things", now)
        self.h.note("https://github.com/nassir90/Baude", "Baude", now - 200 * 86400)
        got = [s["url"] for s in self.h.suggest("github", now)]
        self.assertEqual(got[0], "https://github.com/nassir90/Baude", "its site begins with it: first, however old")
        self.assertEqual(got[1:], ["https://news.ycombinator.com/item?id=1", "https://docs.github.com/en/actions"],
                         "then by frecency: five visits today over one")

    def test_kept_to_its_most_and_the_least_frecent_go(self):
        now = time.time()
        was = emissionhistory.KEPT
        emissionhistory.KEPT = 3
        try:
            self.h.note("https://old.example/", "", now - 300 * 86400)
            for i in range(3):
                self.h.note(f"https://new{i}.example/", "", now)
            self.assertEqual(self.h.suggest("old.example", now), [])
            self.assertEqual(len(self.h.suggest("example", now)), 3)
        finally:
            emissionhistory.KEPT = was

    def test_frecency_buckets(self):
        now = 1_000_000_000
        self.assertEqual(emissionhistory.frecency(2, now - 86400, now), 200)
        self.assertEqual(emissionhistory.frecency(2, now - 20 * 86400, now), 100)
        self.assertEqual(emissionhistory.frecency(1, now - 400 * 86400, now), 10)


if __name__ == "__main__":
    unittest.main()
