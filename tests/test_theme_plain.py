"""A plain skin (themeskin, android/README-themes.md's "A plain skin"): one naming neither surfaces nor cards puts no
paper on Baude's own surfaces, only its keys (the fonts, the primary and Send buttons, the avatars' colours, the
corners, the greeting); a paper skin's keys drawn as well; an empty chat greeted by the hour."""
import os
import sys
import tempfile
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import themeskin  # noqa: E402
from gi.repository import Gdk  # noqa: E402

PLAIN = {"fonts": {"ui": "fonts/Ui.ttf", "heading": "fonts/Heading.ttf", "headingWeight": 480},
         "welcome": {"picture": "skin/mark.png", "size": 44},
         "working": {"picture": "skin/mark.png", "motion": "spin pulse", "period": 3},
         "buttons": {"primary": "ink", "send": {"fill": "#d97757", "ink": "#ffffff", "hover": "#ba5b3c"}},
         "avatars": {"colors": ["#c4613f", "#4f8271", "#6b66a8"], "ink": "#ffffff"},
         "shapes": {"control": 8, "card": 12, "composer": 16}}


def package(skin, where, fonts=None):
    fonts = fonts if fonts is not None else {"ui": "Figtree", "heading": "Source Serif 4"}
    return types.SimpleNamespace(skin=skin, scene=None, dir=where, file=lambda p: None,
                                 font=lambda k: fonts.get(k))


class PlainSkinTest(unittest.TestCase):
    def test_plain_is_a_skin_naming_no_surfaces_nor_cards(self):
        self.assertTrue(themeskin.plain({}))
        self.assertTrue(themeskin.plain(PLAIN))
        self.assertFalse(themeskin.plain(None))
        self.assertFalse(themeskin.plain({"surfaces": {"search": "glass"}}))
        self.assertFalse(themeskin.plain({"cards": {"bot": "greeting"}}))

    def test_no_paper_on_the_apps_own_surfaces(self):
        with tempfile.TemporaryDirectory() as where:
            css = themeskin.css(package(PLAIN, where))
        for paper in (".skin-card", ".ask-card.card {", "skin-foil", "skin-shelf", ".skin-glass"):
            self.assertNotIn(paper, css)
        self.assertIsNone(themeskin.ask_card_for(PLAIN, {"id": "a1"}))

    def test_its_keys_drawn(self):
        with tempfile.TemporaryDirectory() as where:
            css = themeskin.css(package(PLAIN, where))
        self.assertIn('window, popover, tooltip { font-family: "Figtree", sans-serif; }', css)
        self.assertIn('font-family: "Source Serif 4", serif; font-weight: 480;', css)
        self.assertIn("button.suggested-action, button.suggested-action.flat { background-color: @window_fg_color; "
                      "color: @window_bg_color; }", css)
        self.assertIn("button.composer-send:not(.destructive-action) { background-color: rgb(217,119,87)", css)
        # (libadwaita's colorN onto the skin's colours in turn, as the phone picks them: (hash % 14) % their count)
        self.assertIn("avatar.color1 { background-image: none; background-color: rgb(196,97,63)", css)
        self.assertIn("avatar.color4 { background-image: none; background-color: rgb(196,97,63)", css)
        self.assertIn("avatar.color14 { background-image: none; background-color: rgb(79,130,113)", css)
        self.assertIn(".composer-box { border-radius: 16.0px; }", css)
        self.assertIn(".chat-greeting { font-size: 44.0px; }", css)

    def test_without_its_keys_nothing_of_them(self):
        with tempfile.TemporaryDirectory() as where:
            css = themeskin.css(package({}, where, fonts={}))
        for key in ("font-family", "suggested-action", "composer-send", "avatar.color", "chat-greeting"):
            self.assertNotIn(key, css)

    def test_a_paper_skin_draws_them_too(self):
        with tempfile.TemporaryDirectory() as where:
            css = themeskin.css(package({**PLAIN, "surfaces": {"search": "glass"}}, where))
        self.assertIn(".skin-glass", css)
        self.assertIn("button.composer-send", css)


@unittest.skipIf(Gdk.Display.get_default() is None, "no display")
class GreetingTest(unittest.TestCase):
    def test_shown_while_empty_with_the_hours_words(self):
        g = themeskin.Greeting()
        g.follow(True)
        self.assertTrue(g.get_visible())
        self.assertIn(g.label.get_label(), ("Good morning", "Good afternoon", "Good evening"))
        g.follow(False)
        self.assertFalse(g.get_visible())

    def test_no_working_picture_without_the_key(self):
        was = dict(themeskin._state)
        try:
            themeskin._state.update(skin={}, pkg=None)
            self.assertIsNone(themeskin.working())
        finally:
            themeskin._state.update(was)


if __name__ == "__main__":
    unittest.main()
