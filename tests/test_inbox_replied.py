"""An ask written back to doesn't wait on its person till a newer version's put (BaudeInternal#362)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib.inbox import needs_you  # noqa: E402


class RepliedTests(unittest.TestCase):
    def test_reply_acknowledges_till_revised(self):
        ask = {"status": "waiting", "versions": [{"n": 1}], "replied": None}
        self.assertTrue(needs_you(ask))
        ask["replied"] = 1
        self.assertFalse(needs_you(ask), "written back to: not waiting on them")
        ask["versions"].append({"n": 2})
        self.assertTrue(needs_you(ask), "a newer version: waiting on them again")
        self.assertFalse(needs_you({"status": "answered", "versions": [{"n": 1}]}))


if __name__ == "__main__":
    unittest.main()
