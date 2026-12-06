"""A link straight to a member that fails says why from the name that told most (mesh.telling): a name that resolved
and refused over a guess that didn't resolve, named; that none resolved, where none did; nothing once it's linked."""
import os
import sys
import threading
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import backoff, mesh, wire, wording  # noqa: E402

BONJOUR = {"via": "ssh", "dest": "Lab-Air.local", "strict": True}
GUESS = {"via": "ssh", "dest": "lab.local", "strict": True}
HOST = {"via": "ssh", "dest": "lab-host", "strict": True}
NOT_RESOLVED = "ssh: Could not resolve hostname {}: nodename nor servname provided, or not known"
REFUSED_22 = "ssh: connect to host Lab-Air.local port 22: Connection refused"


class TellingTest(unittest.TestCase):
    def test_a_refused_bonjour_name_over_an_unresolved_guess(self):
        got = mesh.telling([(BONJOUR, REFUSED_22, False), (GUESS, NOT_RESOLVED.format("lab.local"), False)])
        self.assertTrue(got.startswith("Lab-Air.local: "), got)
        self.assertEqual(got, wording.say("host_status.remote_login_off", where="Lab-Air.local"))

    def test_a_name_that_answered_is_named_with_what_ssh_said(self):
        got = mesh.telling([(GUESS, NOT_RESOLVED.format("lab.local"), False),
                            (BONJOUR, "Permission denied (publickey).", False)])
        self.assertEqual(got, "Lab-Air.local: Permission denied (publickey).")

    def test_every_name_unresolved_says_so(self):
        got = mesh.telling([(HOST, NOT_RESOLVED.format("lab-host"), False),
                            (GUESS, NOT_RESOLVED.format("lab.local"), False)])
        self.assertEqual(got, wording.say("host_status.none_resolved", names="lab-host, lab.local"))

    def test_a_host_process_s_own_word_over_ssh_s(self):
        said = wording.say("host_status.another_key", host="Lab")
        self.assertEqual(mesh.telling([(BONJOUR, REFUSED_22, False), (HOST, said, True)]), said)

    def test_nothing_failed_nothing_said(self):
        self.assertIsNone(mesh.telling([]))


class FakeMesh:
    """What Found asks of the mesh: one member wanted, its names, and what it logs."""

    def __init__(self, wheres, passes=1):
        self.lock, self.refused, self.logged, self.left = threading.RLock(), set(), [], passes
        self._wheres = wheres

    def name_of(self, _member):
        return "Lab"

    def wants(self, _member, _found=None):
        return self.left > 0

    def wheres(self, _member):
        return list(self._wheres)

    def changed(self):
        self.left -= 1

    def log(self, line):
        self.logged.append(line)

    def unfound(self, _found):
        pass

    def backoff_of(self, _member):
        return backoff.Backoff(mesh.FOUND_RETRY_S)


def run_found(wheres, reach, passes=1, take=None):
    """A Found run to the end over FakeMesh (passes of its names), reaching with reach: (the Found, the mesh)."""
    m = FakeMesh(wheres, passes)
    f = mesh.Found(m, "member-id", wheres)
    if take is not None:
        f.take = lambda ch, info: take(f, ch, info)
    with mock.patch.object(wire, "reach", reach), mock.patch.object(mesh, "FOUND_RETRY_S", (0,)):
        f._run()
    return f, m


class FoundTest(unittest.TestCase):
    def test_the_refused_name_is_kept_and_logged_not_the_last_guess(self):
        def reach(where, timeout=0):
            raise OSError(REFUSED_22 if where["dest"] == "Lab-Air.local" else NOT_RESOLVED.format(where["dest"]))
        f, m = run_found([BONJOUR, HOST, GUESS], reach)
        self.assertEqual(f.error, wording.say("host_status.remote_login_off", where="Lab-Air.local"))
        self.assertEqual(m.logged, [f"mesh: no link straight to Lab yet: {f.error}"])

    def test_a_later_success_clears_it(self):
        def reach(where, timeout=0):
            if where["dest"] == "lab.local":
                return object(), {}
            raise OSError(REFUSED_22)

        def take(f, _ch, _info):  # (linked, and dropped at once: as Out.take leaves it)
            f.error, f.made = None, f.made + 1
        f, _m = run_found([BONJOUR, GUESS], reach, take=take)
        self.assertIsNone(f.error)


if __name__ == "__main__":
    unittest.main()
