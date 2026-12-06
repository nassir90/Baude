"""A full-screen pane over a theme's scene (themeskin): the chat's and the Inbox's on the skin's frosted pane
(glass.pane, 0.55 by default), or both left clear where it's 0, the Inbox's presents then taking clicks."""
import os
import sys
import tempfile
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import themeskin  # noqa: E402


def package(skin, where):
    return types.SimpleNamespace(skin=skin, scene={"nodes": []}, dir=where, file=lambda p: None, font=lambda k: None)


class PaneTest(unittest.TestCase):
    def test_tint_read_from_the_skin(self):
        self.assertEqual(themeskin.pane_tint({}), 0.55)
        self.assertEqual(themeskin.pane_tint(None), 0.55)
        self.assertEqual(themeskin.pane_tint({"glass": {"pane": 0.7}}), 0.7)
        self.assertEqual(themeskin.pane_tint({"glass": {"pane": 3}}), 1.0)
        self.assertEqual(themeskin.pane_tint({"glass": {"pane": "x"}}), 0.55)

    def test_inbox_frosted_unless_the_skin_leaves_it_clear(self):
        with tempfile.TemporaryDirectory() as where:
            css = themeskin.css(package({"surfaces": {"search": "glass"}}, where))
            self.assertIn("window.scene-on .baude-inside { background-color: alpha(@view_bg_color, 0.55);", css)
            self.assertNotIn("scene-inbox .baude-inside", css)  # (the Inbox's pane drawn as the chat's)
            css = themeskin.css(package({"surfaces": {"search": "glass"}, "glass": {"pane": 0}}, where))
            self.assertIn("window.scene-on.scene-inbox .baude-inside { background-color: transparent;", css)


if __name__ == "__main__":
    unittest.main()
