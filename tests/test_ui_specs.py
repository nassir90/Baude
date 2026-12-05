"""schema/ui specs: each one JSON with no key given twice (a second "decisions" silently drops the first's)."""
import glob
import json
import os
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class UiSpecTests(unittest.TestCase):
    def test_no_key_twice(self):
        for path in sorted(glob.glob(os.path.join(ROOT, "schema", "ui", "*.json"))):
            twice = []

            def pairs(items):
                keys = [k for k, _ in items]
                twice.extend(sorted({k for k in keys if keys.count(k) > 1}))
                return dict(items)
            with open(path, encoding="utf-8") as f:
                json.load(f, object_pairs_hook=pairs)
            self.assertEqual(twice, [], os.path.relpath(path, ROOT))


if __name__ == "__main__":
    unittest.main()
