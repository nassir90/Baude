"""A dependency installed but not loading (BaudeInternal#563): Homebrew's vte3 after simdutf was upgraded under it,
its typelib there, its library not loading, its types void. Said as missing, with its repair, not its install."""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import deps  # noqa: E402


class Broken(unittest.TestCase):
    def test_a_typelib_whose_library_doesnt_load_is_missing_with_its_repair(self):
        with mock.patch.object(deps, "gi_loads", return_value=False), \
                mock.patch.object(deps, "typelib_versions", return_value=["3.91"]), \
                mock.patch.object(deps, "platform", return_value="macos"), mock.patch.object(deps, "needed", return_value=True):
            got = deps.info("vte")
        self.assertFalse(got["present"])
        self.assertEqual(got["fix"], "brew upgrade vte3")

    def test_one_that_loads_is_here(self):
        with mock.patch.object(deps, "gi_loads", return_value=True), \
                mock.patch.object(deps, "typelib_versions", return_value=["3.91"]), \
                mock.patch.object(deps, "needed", return_value=True):
            self.assertTrue(deps.info("vte")["present"])

    def test_not_installed_its_install(self):
        with mock.patch.object(deps, "typelib_versions", return_value=[]), \
                mock.patch.object(deps, "platform", return_value="macos"), mock.patch.object(deps, "needed", return_value=True):
            got = deps.info("vte")
        self.assertFalse(got["present"])
        self.assertEqual(got["fix"], "brew install vte3")

    def test_gi_loads_a_real_type(self):
        self.assertTrue(deps.gi_loads("GLib", "2.0", "MainLoop"))
        self.assertFalse(deps.gi_loads("GLib", "2.0", "NoSuchTypeHere"))


if __name__ == "__main__":
    unittest.main()
