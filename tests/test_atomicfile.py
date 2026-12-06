"""Files written whole (baudelib.atomicfile), and Baude's own state when the disk is full (BaudeInternal#537): the
write's given up, the file before it kept, said once, nothing raised; any other failure still raises."""
import errno
import json
import os
import tempfile
import unittest
from unittest.mock import patch

from baudelib import atomicfile


def full(*_a, **_k):
    raise OSError(errno.ENOSPC, "No space left on device")


class AtomicFileTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.path = os.path.join(self.dir, "state", "kept.json")
        self.said = []
        atomicfile.log, atomicfile.full = self.said.append, None
        atomicfile._said.clear()
        self.addCleanup(setattr, atomicfile, "log", None)

    def test_written_whole(self):
        self.assertTrue(atomicfile.write_json(self.path, {"a": 1}, indent=1))
        with open(self.path) as f:
            self.assertEqual(json.load(f), {"a": 1})
        self.assertEqual(os.listdir(os.path.dirname(self.path)), ["kept.json"], "no temporary file left")

    def test_full_disk_keeps_the_one_before_and_says_so_once(self):
        atomicfile.write_json(self.path, {"a": 1})
        with patch("os.replace", side_effect=full):
            self.assertFalse(atomicfile.write_json(self.path, {"a": 2}))
        with open(self.path) as f:
            self.assertEqual(json.load(f), {"a": 1}, "the one before kept")
        self.assertEqual(len(self.said), 1, self.said)
        self.assertIsNotNone(atomicfile.full)
        self.assertEqual(os.listdir(os.path.dirname(self.path)), ["kept.json"], "its temporary file taken away")
        self.assertTrue(atomicfile.write_json(self.path, {"a": 4}))
        with patch("os.replace", side_effect=full):
            atomicfile.write_json(self.path, {"a": 5})
        self.assertEqual(len(self.said), 2, "saved meanwhile: said again")

    def test_quota_too(self):
        def over(*_a, **_k):
            raise OSError(errno.EDQUOT, "Disc quota exceeded")
        with patch("os.replace", side_effect=over):
            self.assertFalse(atomicfile.write(self.path, "x"))

    def test_strict_raises_on_a_full_disk(self):
        with patch("os.replace", side_effect=full):
            with self.assertRaises(OSError):
                atomicfile.write(self.path, "x", strict=True)

    def test_access_rule_not_kept_says_so(self):
        from baudelib import access
        rules = access.Access(type("Server", (), {"state_dir": self.dir})())
        with patch("os.replace", side_effect=full):
            with self.assertRaises(ValueError):
                rules.set_groups({})

    def test_other_failures_still_raise(self):
        def denied(*_a, **_k):
            raise PermissionError(errno.EACCES, "Permission denied")
        with patch("os.replace", side_effect=denied):
            with self.assertRaises(PermissionError):
                atomicfile.write(self.path, "x")

    def test_read_json_fresh_copies_and_follows_writes(self):
        """read_json_fresh: each call a copy of its own (changing it changes nothing kept), the file parsed again once
        it's written (write_json puts a new file in place)."""
        atomicfile.write_json(self.path, {"a": [1]})
        got = atomicfile.read_json_fresh(self.path, {})
        got["a"].append(2)
        self.assertEqual(atomicfile.read_json_fresh(self.path, {}), {"a": [1]})
        atomicfile.write_json(self.path, {"a": [3]})
        self.assertEqual(atomicfile.read_json_fresh(self.path, {}), {"a": [3]})
        self.assertEqual(atomicfile.read_json_fresh(self.path + ".none", {"d": 1}), {"d": 1})


if __name__ == "__main__":
    unittest.main()
