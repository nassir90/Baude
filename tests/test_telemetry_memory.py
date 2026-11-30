"""What a process holds, in telemetry: memsnap's snapshots (each type's count and size, its change since the snapshot
before, the lines allocating while memory's traced), kept by the host as told (Telemetry.keep, read), its own taken
with its processes, rolled up as they age, and as the Telemetry page shows them (memsnap.by_process)."""
import datetime
import json
import os
import sys
import tempfile
import threading
import time
import tracemalloc
import unittest
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import memsnap, telemetry, wire  # noqa: E402


class Leak:
    pass


def held(row, name):
    return next((h for h in row["held"] if h["name"] == name), None)


class Snapshots(unittest.TestCase):
    def test_types_counted_and_their_change(self):
        s = memsnap.Snapper("baude")
        kept = [Leak() for _ in range(3000)]
        first = s.take()
        self.assertEqual((first["app"], first["pid"]), ("baude", os.getpid()))
        self.assertGreater(first["objects"], 3000)
        self.assertGreaterEqual(first["took"], 0)
        self.assertIn("rss", {t["name"] for t in first["totals"]})
        leak = held(first, f"{__name__}.Leak")
        self.assertEqual(leak["count"], 3000)
        self.assertIsNone(leak["count_change"])  # (the first: nothing before it)
        kept += [Leak() for _ in range(500)]
        second = s.take()
        leak = held(second, f"{__name__}.Leak")
        self.assertEqual((leak["count"], leak["count_change"]), (3500, 500))
        self.assertGreater(leak["bytes"], 0)
        self.assertNotIn("sites", second)  # (memory isn't traced)
        self.assertEqual(memsnap.memory_of(json.loads(json.dumps(second)), "baude"), {**second, "app": "baude"})
        wire.DEFS["TelemetryMemory"]  # (the row's type)
        del kept

    def test_counted_in_chunks(self):
        objs = [Leak() for _ in range(memsnap.CHUNK * 2 + 7)] + [[] for _ in range(10)]
        pauses = []
        counts, sizes = memsnap.count_types(objs, lambda: pauses.append(1))
        self.assertEqual((counts[Leak], counts[list]), (memsnap.CHUNK * 2 + 7, 10))
        self.assertEqual(len(pauses), 3)
        self.assertGreater(sizes[Leak], 0)

    def test_a_grower_kept_though_few(self):
        before = {int: (10, 0)}
        counts = memsnap.Counter({str: 100, Leak: 7})
        names = [h["name"] for h in memsnap.held(counts, memsnap.Counter(), before)]
        self.assertIn(f"{__name__}.Leak", names)

    def test_sites_while_traced(self):
        was = tracemalloc.is_tracing()
        memsnap.trace(True)
        try:
            s = memsnap.Snapper("host")
            s.take()
            kept = [bytearray(1000) for _ in range(200)]  # noqa: F841
            row = s.take()
            self.assertTrue(row["sites"])
            self.assertTrue(any(x["where"].startswith(__file__) and (x["bytes_change"] or 0) > 100_000
                                for x in row["sites"]), row["sites"][:3])
            self.assertIn("traced", {t["name"] for t in row["totals"]})
        finally:
            memsnap.trace(False)
        self.assertEqual(tracemalloc.is_tracing(), was)

    def test_soon_off_the_thread(self):
        got = threading.Event()
        rows = []
        memsnap.Snapper("record").soon(lambda r: (rows.append(r), got.set()))
        self.assertTrue(got.wait(10))
        self.assertEqual(rows[0]["app"], "record")


    def test_desktop_snapshot_releases_objects_on_the_gui_thread(self):
        gui_thread = threading.get_ident()
        idles, released, rows = [], [], []
        done = threading.Event()

        class MainThreadOnly:
            def __del__(self):
                released.append(threading.get_ident())

        def collect():
            return [MainThreadOnly() for _ in range(memsnap.UI_CHUNK + 1)]

        with patch.object(memsnap.gc, "get_objects", side_effect=collect):
            memsnap.Snapper("baude").soon(lambda row: (rows.append(row), done.set()), idle=idles.append)
            self.assertFalse(idles.pop()())
            step = idles.pop()
            self.assertTrue(step())
            self.assertEqual(released, [gui_thread] * memsnap.UI_CHUNK)
            self.assertFalse(step())

        self.assertTrue(done.wait(2))
        self.assertEqual(released, [gui_thread] * (memsnap.UI_CHUNK + 1))
        self.assertEqual(rows[0]["objects"], len(released))


def snap(at, count, change, pid=7, app="baude", objects=100):
    return {"at": at, "app": app, "pid": pid, "objects": objects, "totals": [{"name": "rss", "bytes": 1000 * objects}],
            "held": [{"name": "dict", "count": count, "bytes": count * 100, "count_change": change,
                      "bytes_change": None if change is None else change * 100}]}


class Kept(unittest.TestCase):
    def test_told_kept_and_read(self):
        t = telemetry.Telemetry(tempfile.mkdtemp(), "host1")
        now = time.time()
        t.keep({"app": "baude", "pid": 7, "commit": "abc", "wire": 54, "memory": snap(now - 5, 10, None)})
        t.keep({"app": "baude", "pid": 7, "memory": {"at": "never"}})
        got = t.read({"from": now - 100, "what": ["memory"]}, "host1")
        self.assertEqual(len(got["memory"]), 1)
        self.assertEqual((got["memory"][0]["commit"], got["memory"][0]["held"][0]["count"]), ("abc", 10))
        self.assertNotIn("memory", t.read({"from": now - 100, "what": ["metrics"]}, "host1"))
        self.assertNotIn("memory", telemetry.gather.__defaults__[1])  # (older hosts refuse what they don't know)

    def test_host_takes_its_own_with_its_processes(self):
        t = telemetry.Telemetry(tempfile.mkdtemp(), "host1")
        t._write("memory", [t.memory.take()])
        got = t.read({"from": time.time() - 100, "what": ["memory"]}, "host1")["memory"]
        self.assertEqual(got[0]["app"], "host")
        self.assertEqual(got[0]["wire"], wire.VERSION)

    def test_trace_memory_switched_and_kept(self):
        d = tempfile.mkdtemp()
        t = telemetry.Telemetry(d, "host1")
        self.assertFalse(t.state()["trace_memory"])
        try:
            self.assertTrue(t.set({"trace_memory": True})["trace_memory"])
            self.assertTrue(tracemalloc.is_tracing())
            self.assertTrue(telemetry.Telemetry(d, "host1").tracing)
        finally:
            t.set({"trace_memory": False})
        self.assertFalse(tracemalloc.is_tracing())

    def test_rolled_up(self):
        rows = [snap(1000, 10, None), snap(1030, 15, 5, objects=200), snap(1060, 12, -3, objects=300),
                snap(1030, 1, None, pid=8, app="record")]
        out = memsnap.roll(rows, 600)
        self.assertEqual(len(out), 2)
        baude = next(r for r in out if r["app"] == "baude")
        self.assertEqual((baude["at"], baude["span"], baude["objects"]), (600, 600, 200))
        self.assertEqual(baude["totals"], [{"name": "rss", "bytes": 200_000}])
        self.assertEqual(baude["held"][0]["count"], 12)
        self.assertEqual(baude["held"][0]["count_change"], 2)  # (5 - 3: the first's from before them)

    def test_old_days_rolled(self):
        d = tempfile.mkdtemp()
        t = telemetry.Telemetry(d, "host1")
        day = datetime.date.today() - datetime.timedelta(days=3)
        at = datetime.datetime.combine(day, datetime.time(12)).timestamp()
        where = os.path.join(d, "telemetry", "memory")
        os.makedirs(where)
        with open(os.path.join(where, f"{day}.jsonl"), "w") as f:
            f.write("".join(json.dumps(snap(at + 30 * i, 10 + i, 1)) + "\n" for i in range(40)))
        t._prune(datetime.date.today())
        with open(os.path.join(where, f"{day}.jsonl")) as f:
            rows = [json.loads(x) for x in f]
        self.assertLess(len(rows), 5)
        self.assertTrue(all(r["span"] == telemetry.MEMORY_SPANS[0] for r in rows))


class DesktopRecorder(unittest.TestCase):
    def test_socket_write_runs_off_the_calling_thread(self):
        try:
            from telemetryview import Recorder, widgets
        except ImportError:
            self.skipTest("no GTK here")

        caller = threading.get_ident()
        sent, threads = threading.Event(), []

        class Remote:
            def request(self, message, done):
                threads.append(threading.get_ident())
                done({"op": "telemetry_kept"})

        recorder = Recorder.__new__(Recorder)
        recorder.name = "baude"
        recorder.network = SimpleNamespace(here_alive=Remote)
        recorder.profiler = SimpleNamespace(error=None)
        recorder.told_error = None
        recorder.send_work = widgets.WorkerPool(1)
        acknowledgments = []
        recorder.send({"memory": snap(1, 10, None)}, lambda ok: (acknowledgments.append(ok), sent.set()))
        self.assertTrue(sent.wait(2))
        self.assertEqual(acknowledgments, [True])
        self.assertNotEqual(threads, [caller])


class Shown(unittest.TestCase):
    def test_by_process(self):
        rows = [snap(1, 10, None), snap(2, 15, 5), snap(3, 22, 7), snap(2, 4, None, pid=1, app="host")]
        procs = memsnap.by_process(rows)
        self.assertEqual([p["app"] for p in procs], ["host", "baude"])
        self.assertEqual(procs[1]["grew"], [("dict", 12, 1200)])
        self.assertEqual(procs[0]["grew"], [])
        self.assertEqual(procs[1]["totals"], {"rss": 100_000})
        self.assertEqual([memsnap.said_count(n) for n in (950, 12_345, 1_234_567)], ["950", "12.3k", "1.2M"])

    def test_said(self):
        try:
            import telemetryview
        except ImportError:
            self.skipTest("no GTK here")
        p = memsnap.by_process([snap(1, 10, None), snap(2, 15, 5, objects=1_234_567)])[0]
        self.assertEqual(telemetryview.memory_said(p), f"{telemetryview.said_size(1_234_567_000)} · 1.2M Objects")
        self.assertEqual(telemetryview.said_bytes(64 * 1024), "+64 kB")


if __name__ == "__main__":
    unittest.main()
