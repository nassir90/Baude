"""The mesh's subscriptions tool says each subscription's usage, for a Bot spawning work (BaudeInternal#538)."""
import unittest

from baudelib import meshtools


class SubscriptionsUsage(unittest.TestCase):
    def test_usage_by_subscription(self):
        info = {"models": [{"value": "opus"}, {"value": "codex/gpt-5.5"}], "providers": []}
        got = {"claude_cli": True, "missing": {}, "defaults": {"claude": "acct1"}, "disabled": [],
               "accounts": [{"id": "acct1", "provider": "claude", "name": "Work", "kind": "folder"}],
               "last_usage": {"acct1": {"read": 1700000000, "usage": [
                   {"name": "Seven day", "key": "seven_day", "percent": 91.5, "resets": 1700100000},
                   {"name": "Five hour", "key": "five_hour", "percent": 12.0}]}}}
        subs = {(s["provider"], s["id"]): s for s in meshtools.subscriptions_of(info, got)}
        work = subs[("claude", "acct1")]
        self.assertEqual(work["usage"], [
            {"window": "seven_day", "percent": 91.5, "resets": 1700100000, "read": 1700000000},
            {"window": "five_hour", "percent": 12.0, "read": 1700000000}])
        self.assertEqual(subs[("claude", "")]["usage"], [], "its CLI sign-in: none read yet")
        self.assertIn("usage", meshtools.SCHEMAS["subscriptions"][0])


if __name__ == "__main__":
    unittest.main()
