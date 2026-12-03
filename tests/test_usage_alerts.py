"""Usage alerts (BaudeInternal#543): a subscription at 95% of a whole window, its chats running on it counted;
dismissed for every head till its window resets, kept over a restart."""
import tempfile
import time
import unittest
from unittest.mock import patch

from baudelib import usagealerts


class Session:
    def __init__(self, key, state, archived=False):
        self.key, self.st, self.meta = key, state, {"archived": archived}

    def subscription(self):
        return self.key

    def state(self):
        return self.st


class Server:
    sessions = {"a": Session("work", "working"), "b": Session("work", "idle"), "c": Session("work", "working", True),
                "d": Session("", "working"), "e": Session(None, "working")}


class UsageAlertsTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.resets = time.time() + 9000.4
        usage = {"work": (time.time(), [("five_hour", 40.0, time.time() + 100), ("seven_day", 96.4, self.resets),
                                        ("seven_day_opus", 99.0, self.resets)]),
                 "": (time.time() - 60, [("five_hour", 99.0, time.time() - 5)])}  # (reset since: not said)
        for p in (patch("baudelib.accounts.last_usage", return_value=usage),
                  patch("baudelib.accounts.seen_limits", return_value=None),
                  patch("baudelib.accounts.account", side_effect=lambda k: {"name": "Work"} if k == "work" else None)):
            p.start()
            self.addCleanup(p.stop)

    def test_whole_window_at_95_with_running_chats(self):
        told = []
        alerts = usagealerts.UsageAlerts(Server(), self.dir, changed=lambda: told.append(1))
        alerts.look()
        self.assertEqual(alerts.state(), [{"key": "work", "provider": "claude", "window": "seven_day", "percent": 96,
                                           "name": "Work", "chats": 1, "resets": round(self.resets)}])
        self.assertEqual(told, [1])
        alerts.look()
        self.assertEqual(told, [1], "unchanged: not told again")

    def test_turns_newer_word_wins(self):
        with patch("baudelib.accounts.seen_limits", return_value=([("seven_day", 50.0, self.resets)], time.time() + 1)):
            alerts = usagealerts.UsageAlerts(Server(), self.dir)
            alerts.look()
            self.assertEqual(alerts.state(), [])

    def test_dismissed_for_everyone_and_kept(self):
        alerts = usagealerts.UsageAlerts(Server(), self.dir)
        alerts.look()
        a = alerts.state()[0]
        alerts.dismiss(a["key"], a["window"], float(a["resets"]) + 0.2)
        self.assertEqual(alerts.state(), [])
        again = usagealerts.UsageAlerts(Server(), self.dir)
        again.look()
        self.assertEqual(again.state(), [], "dismissed over a restart")


if __name__ == "__main__":
    unittest.main()
