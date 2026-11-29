"""A phone's links' drops kept by its host as told (telemetry.link_of, Telemetry.keep and read) and said in Connections
(telemetryview.link_said, as the phone's Telemetry page says them: LinkTelemetryTest.connectionsRows)."""
import os
import sys
import tempfile
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import telemetry  # noqa: E402

ROWS = [{"at": 1, "app": "phone", "kind": "screen_off", "screen": False},
        {"at": 2, "app": "phone", "kind": "down", "host": "h1", "name": "Studio", "place": "lan", "reason": "silent",
         "cause": "frozen", "up_seconds": 754},
        {"at": 3, "app": "phone", "kind": "failed", "host": "h1", "name": "Studio", "place": "lan", "reason": "timeout",
         "attempts": 1, "error": "java.net.SocketTimeoutException: timeout"},
        {"at": 4, "app": "phone", "kind": "up", "host": "h1", "name": "Studio", "place": "lan", "down_seconds": 42,
         "attempts": 2}]


class LinkRows(unittest.TestCase):
    def test_link_of(self):
        r = telemetry.link_of({"at": 1.23456, "kind": "down", "host": "h", "place": "lan", "reason": "silent",
                               "cause": "gremlins", "up_seconds": 3.21, "attempts": True, "screen": False, "extra": 1},
                              "phone", {"commit": "abc", "wire": 53})
        self.assertEqual(r, {"at": 1.235, "app": "phone", "kind": "down", "commit": "abc", "wire": 53, "host": "h",
                             "place": "lan", "reason": "silent", "up_seconds": 3.21, "screen": False})
        self.assertIsNone(telemetry.link_of({"at": 1, "kind": "exploded"}, "phone"))
        self.assertIsNone(telemetry.link_of({"kind": "up"}, "phone"))

    def test_kept_and_read(self):
        t = telemetry.Telemetry(tempfile.mkdtemp(), "host1")
        t.on = True
        now = time.time()
        t.keep({"app": "phone", "pid": 1, "commit": "abc", "wire": 53,
                "links": [{**r, "at": now - 10 + r["at"]} for r in ROWS]})
        got = t.read({"from": now - 100, "what": ["links"]}, "host1")["links"]
        self.assertEqual([r["kind"] for r in got], ["screen_off", "down", "failed", "up"])
        self.assertEqual(got[1]["up_seconds"], 754.0)
        self.assertEqual(got[1]["commit"], "abc")

    def test_said(self):
        try:
            import telemetryview
        except ImportError:
            self.skipTest("no GTK here")
        shown = telemetryview.link_rows(ROWS)
        self.assertEqual([r["kind"] for r in shown], ["up", "failed", "down"])
        self.assertEqual([telemetryview.link_said(r) for r in shown], [
            ("Studio Back After 42s", "lan · 2 Tries"),
            ("Studio Didn't Connect: timeout", "lan · 1 Try · java.net.SocketTimeoutException: timeout"),
            ("Studio Dropped: silent", "lan · Up 12m 34s · frozen")])


if __name__ == "__main__":
    unittest.main()
