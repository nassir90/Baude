"""A host's groups of hosts, which its access rules can name (BaudeInternal#319)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import access  # noqa: E402

A, B, C = "11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222", \
    "33333333-3333-4333-8333-333333333333"


class GroupTests(unittest.TestCase):
    def test_a_rule_naming_a_group_lets_its_members_in(self):
        groups = access.clean_groups({"mine": [A, B, "not an id"]})
        self.assertEqual(groups, {"mine": [A, B]})
        rule = access.clean({"who": "chosen", "members": ["group:mine", C, "group:bad/name", "not an id"]})
        self.assertEqual(rule["members"], ["group:mine", C])
        self.assertTrue(access.lets(rule, A, groups) and access.lets(rule, B, groups) and access.lets(rule, C, groups))
        self.assertFalse(access.lets(rule, "44444444-4444-4444-8444-444444444444", groups))
        self.assertFalse(access.lets(rule, A, {}), "a group that's gone lets none of it in")
        with self.assertRaises(ValueError):
            access.clean_groups({"": [A]})


if __name__ == "__main__":
    unittest.main()
