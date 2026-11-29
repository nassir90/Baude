"""What telemetry found taking the window's time and memory (2026-11-29), kept from coming back: an ask's picture
decoded once for all that show it, and no larger than an ask draws it; is_here's answers remembered; a listener of
the network's, and a GTK method run on the main loop, counted under their own names. No window."""
import os
import struct
import sys
import tempfile
import unittest
import zlib

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import gi  # noqa: E402

gi.require_version("Gtk", "4.0")
from gi.repository import Gtk  # noqa: E402

from baudelib import client, counters  # noqa: E402


def png(w, h):
    """A plain grey PNG w by h."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xffffffff)
    raw = b"".join(b"\x00" + b"\x80\x80\x80" * w for _ in range(h))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + \
        chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


class StillsTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        Gtk.init()
        import inboxview
        cls.inbox = inboxview

    def setUp(self):
        self.inbox._STILLS.clear()

    def test_a_tall_picture_is_decoded_no_larger_than_an_ask_draws_it(self):
        tex = self.inbox.still_texture(png(400, 3000), 1.0)
        self.assertEqual(max(tex.get_width(), tex.get_height()), self.inbox.STILL_EDGE)

    def test_a_small_picture_is_its_own_size(self):
        tex = self.inbox.still_texture(png(300, 200), 2.0)
        self.assertEqual((tex.get_width(), tex.get_height()), (300, 200))

    def test_every_picture_that_shows_it_shares_one_texture(self):
        data = png(500, 400)
        self.assertIs(self.inbox.still_texture(data, 2.0), self.inbox.still_texture(bytes(data), 2.0))
        self.assertEqual(len(self.inbox._STILLS), 1)

    def test_past_its_budget_the_least_lately_used_goes(self):
        was = self.inbox.STILLS_BYTES
        self.inbox.STILLS_BYTES = 3 * 200 * 200 * 4
        try:
            first = png(200, 200)
            self.inbox.still_texture(first, 1.0)
            for n in range(1, 5):
                self.inbox.still_texture(png(200, 200 - n), 1.0)
            self.assertLessEqual(len(self.inbox._STILLS), 3)
            import hashlib
            self.assertNotIn(hashlib.blake2b(first, digest_size=16).digest(), [k[0] for k in self.inbox._STILLS])
        finally:
            self.inbox.STILLS_BYTES = was


class IsHereTest(unittest.TestCase):
    def test_this_machine_and_home(self):
        import socket
        name = socket.gethostname()
        self.assertTrue(client.is_here({"host": name, "home": os.path.expanduser("~")}))
        self.assertTrue(client.is_here({"host": name.upper()}))
        self.assertFalse(client.is_here({"host": "elsewhere-" + name, "home": os.path.expanduser("~")}))
        self.assertFalse(client.is_here({"host": name, "home": "/nowhere/else"}))
        self.assertFalse(client.is_here(None))

    def test_another_home_is_found_again(self):
        import socket
        name, was = socket.gethostname(), os.environ.get("HOME")
        with tempfile.TemporaryDirectory() as home:
            try:
                self.assertFalse(client.is_here({"host": name, "home": home}))
                os.environ["HOME"] = home
                self.assertTrue(client.is_here({"host": name, "home": home}))
            finally:
                os.environ["HOME"] = was


class NamesTest(unittest.TestCase):
    def test_a_gtk_method_run_on_the_main_loop_is_named_by_it(self):
        box = Gtk.Box()
        wrapped = (lambda fn: (lambda: fn() and False))(box.queue_draw)  # (as sessionlist.on_main wraps it)
        self.assertEqual(counters.callable_name(wrapped), "gi.repository.Gtk.Box.queue_draw")

    def test_each_network_listener_is_counted_on_its_own(self):
        def heard():
            pass
        counters.COUNTERS.take()
        client.Network.tell_one(heard)
        names = [c["name"] for c in (counters.COUNTERS.take() or {}).get("counts", [])]
        self.assertIn(f"network.{__name__}.NamesTest.test_each_network_listener_is_counted_on_its_own.<locals>.heard",
                      names)


if __name__ == "__main__":
    unittest.main()
