"""Network's servers.json: its periodic save off dispatch's thread (the GTK main loop's in the apps), one at once, and
the file parsed again only once it's changed."""
import json
import os
import shutil
import tempfile
import threading
import time
import unittest
from unittest import mock

from baudelib import client


class Dispatch:
    """dispatch as the apps have it: fns run on a thread of its own, one at a time."""

    def __init__(self):
        self.calls = []
        self.cv = threading.Condition()
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def __call__(self, fn):
        with self.cv:
            self.calls.append(fn)
            self.cv.notify()

    def run(self):
        while True:
            with self.cv:
                while not self.calls:
                    self.cv.wait()
                fn = self.calls.pop(0)
            fn()


def wait(cond, what, timeout=5):
    end = time.time() + timeout
    while time.time() < end:
        if cond():
            return
        time.sleep(0.01)
    raise AssertionError(f"timed out: {what}")


class NetworkSave(unittest.TestCase):
    def setUp(self):
        self.home = tempfile.mkdtemp()
        self.path = os.path.join(self.home, "servers.json")
        with open(self.path, "w") as f:
            json.dump({"servers": {"ssh:box": {"where": {"via": "ssh", "dest": "box"}, "by_hand": True,
                                               "info": {"name": "box"}}},
                       "removed": ["gone"]}, f)
        nowhere = os.path.join(self.home, "no.sock")
        patches = [mock.patch.object(client.wire, "socket_path", lambda: nowhere),
                   mock.patch.object(client.Remote, "start", lambda r: r)]  # (nothing reached)
        for p in patches:
            p.start()
            self.addCleanup(p.stop)
        self.dispatch = Dispatch()
        self.net = client.Network(self.dispatch, home=self.home)
        self.addCleanup(self.net.stopped.set)
        self.addCleanup(shutil.rmtree, self.home, True)

    def test_changed_saves_off_the_dispatch_thread(self):
        saves, heard, real = [], [], self.net.save

        def save(*a, **kw):
            saves.append(threading.current_thread())
            time.sleep(0.2)  # (a big file's)
            return real(*a, **kw)
        self.net.save = save
        self.net.listen(lambda: heard.append(threading.current_thread()))
        self.net.saved_at = 0.0
        self.net.changed()
        wait(lambda: heard and saves, "changed heard and saved")
        self.assertIs(heard[0], self.dispatch.thread, "listeners are told through dispatch")
        self.assertIsNot(saves[0], self.dispatch.thread, "the save isn't on dispatch's thread")
        # (another change meanwhile, the save still under way: no second save started)
        self.net.saved_at = 0.0
        self.net.changed()
        wait(lambda: len(heard) == 2, "second change heard")
        self.assertEqual(len(saves), 1, "one save at once")
        wait(lambda: not self.net.saving, "the save done")
        with open(self.path) as f:
            self.assertIn("ssh:box", json.load(f)["servers"])
        # (soon after one: not saved again)
        self.net.changed()
        wait(lambda: len(heard) == 3, "third change heard")
        self.assertEqual(len(saves), 1, "at most once per 5 s")

    def test_forced_save_waits_for_the_background_one(self):
        inside, real = [], self.net._save_all

        def save_all():
            inside.append(1)
            self.assertEqual(len(inside), 1, "two saves at once")
            time.sleep(0.1)
            real()
            inside.pop()
        self.net._save_all = save_all
        self.net.save_later()
        self.net.save(force=True)
        wait(lambda: not self.net.saving, "the background save done")
        self.assertEqual(os.listdir(self.home), ["servers.json"], "no tmp file left")

    def test_file_parsed_again_only_once_changed(self):
        loads = []
        real = client.json.loads

        def counting(s, *a, **kw):
            loads.append(1)
            return real(s, *a, **kw)
        with mock.patch.object(client.json, "loads", counting):
            first = self.net._file()
            self.net.saved(), self.net.removed_saved(), self.net._file()
            self.assertEqual(loads, [], "not parsed again: unchanged since it was read")
            first["servers"]["ssh:box"]["info"]["name"] = "changed"  # (a caller's copy, changed)
            self.net.saved()["ssh:box"]["where"]["dest"] = "elsewhere"
            self.assertEqual(self.net._file()["servers"]["ssh:box"]["info"]["name"], "box", "the cache isn't changed")
            self.assertEqual(self.net.saved()["ssh:box"]["where"]["dest"], "box")
            with open(self.path, "w") as f:  # (changed by the other app)
                json.dump({"servers": {}, "removed": ["gone", "also"]}, f)
            self.net.save()
            self.assertEqual(len(loads), 1, "one parse a save")
            self.net._file()
            self.assertEqual(len(loads), 2, "parsed again once it's changed (by the save)")
            self.assertEqual(self.net.removed_saved(), {"gone", "also"})
            self.assertEqual(len(loads), 2)


if __name__ == "__main__":
    unittest.main()
