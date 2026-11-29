"""A start a Bot's chat (or its subchat) sends carries the Bot it's of: the wire takes it (BaudeInternal#339)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import wire  # noqa: E402


class StartBotOf(unittest.TestCase):
    def test_bot_of_taken(self):
        msg = {"op": "start", "req": 1, "cwd": "/tmp", "spawned_by": "11111111-1111-4111-8111-111111111111",
               "bot_of": {"id": "22222222-2222-4222-8222-222222222222", "name": "Recovery", "host": "h"}}
        self.assertIsNone(wire.check(msg))

    def test_bot_of_needs_its_id(self):
        self.assertIsNotNone(wire.check({"op": "start", "req": 1, "cwd": "/tmp", "bot_of": {"name": "Recovery"}}))


if __name__ == "__main__":
    unittest.main()
