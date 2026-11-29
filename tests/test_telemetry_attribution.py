"""Telemetry put down to code: programs timed with how they ended, a dispatched callback named by what it runs, a
log's warning by where it was logged from (or the callback it came after), and picks with their stretch. No GTK."""
import functools
import os
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import aim, counters, errorbook, telemetry  # noqa: E402
import gitread  # noqa: E402


class Window:
    def took(self, reply):
        return reply


def done(reply):
    return reply


def on_main(fn):  # (sessionlist.on_main's wrapper, as it hands GLib.idle_add)
    return lambda: fn() and False


class ProgramTests(unittest.TestCase):
    def setUp(self):
        counters.count_programs()
        counters.COUNTERS.take()

    def counted(self, name):
        row = counters.COUNTERS.take()
        return next(c for c in row["counts"] if c["kind"] == "subprocess" and c["name"] == name)

    def test_timed_with_how_each_ended(self):
        subprocess.run(["true"])
        subprocess.run(["false"])
        subprocess.run(["sh", "-c", "kill -TERM $$"])
        with self.assertRaises(subprocess.TimeoutExpired):
            subprocess.run(["sleep", "5"], timeout=0.2)
        with self.assertRaises(OSError):
            subprocess.run(["/nonexistent/baude-program"])
        row = counters.COUNTERS.take()
        got = {c["name"]: c for c in row["counts"] if c["kind"] == "subprocess"}
        self.assertEqual(got["true"]["count"], 1)
        self.assertNotIn("failures", got["true"])
        self.assertGreater(got["true"]["seconds"], 0)
        self.assertGreater(got["true"]["max"], 0)
        self.assertEqual(got["false"]["failures"], {"nonzero": 1})
        self.assertEqual(got["sh"]["failures"], {"signal": 1})
        self.assertEqual(got["sleep"]["failures"], {"timeout": 1})
        self.assertGreaterEqual(got["sleep"]["seconds"], 0.2)
        self.assertEqual(got["baude-program"], {**got["baude-program"], "count": 1, "failures": {"unstarted": 1}})

    def test_kept_and_added_up_old_rows_too(self):
        subprocess.run(["false"])
        row = counters.COUNTERS.take()
        kept = telemetry.counters_of(row, "baude")
        old = {"at": 1.0, "from": 0.0, "app": "baude",
               "counts": [{"kind": "subprocess", "name": "false", "count": 3, "seconds": 0.0, "max": None}]}
        c = next(c for c in telemetry.counted([kept, old]) if c["name"] == "false")
        self.assertEqual((c["count"], c["failures"]), (4, {"nonzero": 1}))
        self.assertGreater(c["max"], 0)
        bad = telemetry.counters_of({**row, "counts": [{**row["counts"][0], "failures": {"nope": 2, "signal": True}}]},
                                    "baude")
        self.assertNotIn("failures", bad["counts"][0])
        counters.COUNTERS.give_back(row)
        self.assertEqual(self.counted("false")["failures"], {"nonzero": 1})

    def test_git_subcommands_are_attributed_without_operands(self):
        self.assertEqual(counters.program_of(["/usr/bin/git", "-C", "/private/repo", "-c", "key=value",
                                              "log", "private-branch"]), "git log")
        self.assertEqual(counters.program_of([b"git", b"--git-dir=/private/repo", b"fetch", b"private-remote"]),
                         "git fetch")
        self.assertEqual(counters.program_of(["git", "private-alias", "private-branch"]), "git")
        self.assertEqual(counters.program_of(["git", "log"], shell=True), "git")


class GitHistoryTests(unittest.TestCase):
    @patch("lookupgit.git_exe", return_value="git")
    @patch("lookupgit.subprocess.run")
    def test_history_retries_only_for_the_legacy_option(self, run, _git_exe):
        option = "--diff-merges=first-parent"
        run.side_effect = subprocess.TimeoutExpired("git log", 60)
        self.assertEqual(gitread.git_log(os.getcwd(), ["main"]), [])
        self.assertEqual(run.call_count, 1)

        run.reset_mock(side_effect=True)
        run.return_value = subprocess.CompletedProcess([], 128, b"", b"fatal: bad revision 'main'\n")
        self.assertEqual(gitread.git_log(os.getcwd(), ["main"]), [])
        self.assertEqual(run.call_count, 1)

        run.reset_mock()
        run.side_effect = [subprocess.CompletedProcess([], 128, b"", f"fatal: unrecognized argument: {option}\n".encode()),
                           subprocess.CompletedProcess([], 0, b"", b"")]
        self.assertEqual(gitread.git_log(os.getcwd(), ["main"]), [])
        first, second = (call.args[0] for call in run.call_args_list)
        self.assertIn(option, first)
        self.assertEqual(second, [arg for arg in first if arg != option])


class CallbackNameTests(unittest.TestCase):
    def test_wrappers_named_by_what_they_run(self):
        win, msg = Window(), {"op": "x"}
        name = counters.callable_name
        self.assertEqual(name(on_main(lambda m=msg, done=done: done(m))), f"{__name__}.done")
        self.assertEqual(name(on_main(lambda: win.took(msg))), f"{__name__}.Window.took")
        self.assertEqual(name(on_main(functools.partial(win.took, msg))), f"{__name__}.Window.took")
        self.assertEqual(name(on_main(lambda: done({"error": len(msg)}))), f"{__name__}.done")
        dispatch = (lambda fn: on_main(lambda: fn() and False))  # (recordstore.network's, a lambda in a lambda)
        self.assertEqual(name(dispatch(lambda: win.took(1))), f"{__name__}.Window.took")
        wrapped = functools.wraps(done)(lambda *a: done(*a))
        self.assertEqual(name(wrapped), f"{__name__}.done")

    def test_a_lambda_calling_nothing_of_ours_named_by_its_line(self):
        win = Window()
        inner = lambda: win is not None and len("x")  # noqa: E731
        got = counters.callable_name(on_main(inner))
        self.assertEqual(got, f"{__name__}.CallbackNameTests.test_a_lambda_calling_nothing_of_ours_named_by_its_line"
                              f".<locals>.<lambda>:{inner.__code__.co_firstlineno}")
        self.assertEqual(counters.callable_name(print), "builtins.print")

    def test_timed_names_running_and_last(self):
        counters.COUNTERS.take()
        seen = []
        run = counters.timed(on_main(lambda: seen.append(counters.MAIN["running"])))
        run()
        self.assertEqual(seen[0], counters.MAIN["last"])
        self.assertIsNone(counters.MAIN["running"])
        row = counters.COUNTERS.take()
        self.assertIn(seen[0], [c["name"] for c in row["counts"] if c["kind"] == "callback"])


def logs_here(**kw):
    return errorbook.logged("Gtk-WARNING", "Allocating size to GtkBox 0x7f00deadbeef without calling measure",
                            sys._getframe(), **kw)


class LogTests(unittest.TestCase):
    def test_where_it_was_logged_from(self):
        e = logs_here(running="windowproc.Window.took")
        self.assertEqual(e["stack"][0], "(in callback windowproc.Window.took)")
        self.assertTrue(e["stack"][-1].endswith(" logs_here"), e["stack"])
        self.assertEqual((e["file"], e["function"]), ("tests/test_telemetry_attribution.py", "logs_here"))
        self.assertEqual(e["fingerprint"], "log:Gtk-WARNING:Allocating size to GtkBox # without calling measure"
                                           "@tests/test_telemetry_attribution.py:logs_here")
        self.assertEqual(logs_here()["fingerprint"], e["fingerprint"], "the same, wherever its line moves")
        self.assertLessEqual(len(e["stack"]), errorbook.STACK_MAX)

    def test_after_the_last_callback_with_none_of_ours_running(self):
        e = logs_here(last="sessionlist.Sidebar.refresh", loop=logs_here.__code__)  # (the loop's frame: none in it)
        self.assertEqual(e["stack"], ["(after callback sessionlist.Sidebar.refresh)"])
        self.assertEqual(e["fingerprint"], "log:Gtk-WARNING:Allocating size to GtkBox # without calling measure")
        self.assertIsNone(e.get("file"))


class PickWindowTests(unittest.TestCase):
    def test_picks_say_their_stretch(self):
        k = {"function": "windowproc:Window.took", "count": 3, "seconds": 1.5, "from": 100.0, "to": 86500.0}
        self.assertEqual(aim.pick_of(k), k)
        self.assertNotIn("from", aim.pick_of({**k, "from": None}))

    def test_aim_adds_the_window(self):
        t = object.__new__(telemetry.Telemetry)
        t.picked, t.named = {}, {}
        rows = [{"app": "baude", "at": 990.0, "from": 900.0, "counts": [
            {"kind": "function", "name": "windowproc:Window.took", "count": 2, "seconds": 1.0, "own": 0.5,
             "within": []}]}]
        t.rows = lambda kind, start, end, limit: rows
        t._profile_host = t.changed = lambda: None
        t.aim(now=1000.0)
        got = t.picked["baude"][0]
        self.assertEqual((got["from"], got["to"]), (1000.0 - aim.SINCE_S, 1000.0))


if __name__ == "__main__":
    unittest.main()
