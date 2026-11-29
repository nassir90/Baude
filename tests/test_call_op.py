"""The mesh's call_op tool (BaudeInternal#327): one of a host's wire operations, with its arguments."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import meshtools  # noqa: E402


class CallOpTests(unittest.TestCase):
    def test_sends_the_op_with_its_args(self):
        sent = []
        mesh = object.__new__(meshtools.Mesh)
        mesh.where = lambda host: {"via": "local", "host": host}
        mesh.request = lambda where, msg, timeout=30: sent.append((where, msg, timeout)) or \
            {"op": "deps", "req": 1, "deps": []}
        got = mesh.call_op({"op": "deps", "args": {"what": "list", "op": "quit", "as": "x"}, "host": "lab",
                            "timeout_s": 5})
        self.assertEqual(got, {"op": "deps", "deps": []})
        self.assertEqual(sent, [({"via": "local", "host": "lab"}, {"op": "deps", "what": "list"}, 5)],
                         "its own fields never taken from its args")
        mesh.request = lambda where, msg, timeout=30: {"op": "error", "error": "no such op"}
        with self.assertRaises(ValueError):
            mesh.call_op({"op": "nope"})
        self.assertIn("call_op", meshtools.ASKED, "asked about, as Bash is")


if __name__ == "__main__":
    unittest.main()
