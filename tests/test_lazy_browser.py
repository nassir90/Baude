"""A Bot's browser not started for its Browser page while it'd only be a blank page (BaudeInternal#484): not running
and no pages to open again. Its host answers a lazy watch with idle; anything else watches as before."""
import os
import sys
import tempfile
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import emissionlink, wire  # noqa: E402
from baudelib.serverrun import ServerRunning  # noqa: E402


class Idle(unittest.TestCase):
    def test_blank_only_when_not_running_and_nothing_to_reopen(self):
        with tempfile.TemporaryDirectory() as d:
            with mock.patch.object(emissionlink, "profile_socket", return_value=os.path.join(d, "none.sock")), \
                    mock.patch.object(emissionlink, "open_pages", return_value=([], 0, None)):
                self.assertTrue(emissionlink.idle_browser("bot-1"))
            with mock.patch.object(emissionlink, "profile_socket", return_value=os.path.join(d, "none.sock")), \
                    mock.patch.object(emissionlink, "open_pages", return_value=(["https://example.com"], 0, "idle")):
                self.assertFalse(emissionlink.idle_browser("bot-1"), "pages to open again: started for them")
            import socket
            path = os.path.join(d, "up.sock")
            srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            srv.bind(path)
            srv.listen(1)
            try:
                with mock.patch.object(emissionlink, "profile_socket", return_value=path), \
                        mock.patch.object(emissionlink, "open_pages", return_value=([], 0, None)):
                    self.assertFalse(emissionlink.idle_browser("bot-1"), "running: watched")
            finally:
                srv.close()

    def test_a_lazy_watch_of_a_blank_browser_is_answered_idle(self):
        sent = []
        conn = types.SimpleNamespace(send=sent.append)
        with mock.patch.object(emissionlink, "idle_browser", return_value=True), \
                mock.patch.object(emissionlink, "call_bot", side_effect=AssertionError("started")):
            ServerRunning.emission_watch(types.SimpleNamespace(), conn, 7, {"id": "bot-1", "name": "Juniper"},
                                         {"op": "emission_watch", "lazy": True})
        self.assertEqual(sent, [{"op": "emission_watch_end", "req": 7, "idle": True}])
        self.assertIsNone(wire.refusal({"op": "emission_watch", "req": 1, "bot": {"id": "b", "name": "J"}, "lazy": True}))


if __name__ == "__main__":
    unittest.main()
