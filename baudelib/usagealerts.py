"""Usage alerts (BaudeInternal#543): each subscription in use here at ALERT_AT% or more of one of its whole windows
(five_hour, seven_day: accounts.WHOLE_WINDOWS), as last read or as its chats' turns last said it, while that window's
reset is ahead; with how many of its chats are running on it. Every head lists them in its Inbox's Warnings, each
dismissed for everyone till that window resets (dismiss), and says a new one once in a toast. Worked out as the host's
health is looked at (hosthealth.Health.watch), the server told when they change."""
import json
import os
import threading
import time

from baudelib import accounts

ALERT_AT = 95  # (percent of a whole window used, from which it's said)
FILE = "usage_alerts_dismissed.json"  # (in the host's state folder: [[key, window, resets]] dismissed)


class UsageAlerts:
    def __init__(self, server, state_dir, changed=lambda: None):
        self.server, self.state_dir, self.changed = server, state_dir, changed
        self.items, self.lock = [], threading.Lock()
        self.dismissed = self._read()

    def _read(self):
        try:
            with open(os.path.join(self.state_dir, FILE), encoding="utf-8") as f:
                return {tuple(d) for d in json.load(f) if isinstance(d, list) and len(d) == 3}
        except (OSError, ValueError, TypeError):
            return set()

    def _write(self):
        path = os.path.join(self.state_dir, FILE)
        try:
            with open(path + ".tmp", "w", encoding="utf-8") as f:
                json.dump(sorted(list(d) for d in self.dismissed), f)
            os.replace(path + ".tmp", path)
        except OSError:  # (a full disk: dismissed till the host restarts)
            pass

    def _limits(self, key):
        """A subscription's limits [(window, percent, resets)]: the latest of its last read and its turns' word."""
        read = accounts.last_usage().get(key)
        seen = accounts.seen_limits(self.state_dir, key)
        both = [(at, limits) for at, limits in ((read and read[0], read and read[1]), (seen and seen[1], seen and seen[0]))
                if limits]
        return max(both, key=lambda b: b[0] or 0)[1] if both else []

    def look(self):
        """Worked out again; the server told if they've changed."""
        now, chats = time.time(), {}
        for s in list(self.server.sessions.values()):
            key = s.subscription()
            if key is not None and not s.meta.get("archived"):
                running = s.state() == "working"
                program = accounts.key_provider(key)
                chats.setdefault((key, program), 0)
                chats[(key, program)] += running
        items = []
        for (key, provider), running in sorted(chats.items()):
            for window, percent, resets in self._limits(key):
                resets = None if resets is None else round(resets)  # (whole seconds: what a dismissal's matched by)
                if window not in accounts.WHOLE_WINDOWS or percent < ALERT_AT or resets is not None and resets <= now:
                    continue
                if (key, window, resets) in self.dismissed:
                    continue
                account = accounts.account(key)
                items.append({"key": key, "provider": provider, "window": window, "percent": round(float(percent)),
                              "name": account["name"] if account else provider.capitalize(),
                              "chats": running, **({"resets": resets} if resets is not None else {})})
        with self.lock:
            was, self.items = self.items, items
            self.dismissed = {d for d in self.dismissed if d[2] is None or d[2] > now}  # (reset since: forgotten)
        if was != items:
            self.changed()

    def dismiss(self, key, window, resets):
        """Dismissed for every head, till that window resets."""
        with self.lock:
            self.dismissed.add((key, window, None if resets is None else round(resets)))
            self._write()
        self.look()

    def state(self):
        with self.lock:
            return list(self.items)
